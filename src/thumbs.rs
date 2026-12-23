use std::collections::hash_map::DefaultHasher;
use std::collections::{HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use image::imageops::FilterType;

use crate::model::MediaKind;

pub const THUMB_SIZE: u32 = 256;

#[derive(Debug, Clone)]
pub struct ThumbRequest {
    pub item_id: i64,
    pub path: String,
    pub modified_ts: i64,
    pub kind: MediaKind,
}

#[derive(Debug, Clone)]
pub struct ThumbReady {
    pub item_id: i64,
    pub thumb_path: PathBuf,
    pub duration_secs: Option<f64>,
}

struct QueueState {
    /// LIFO stack so the most recently visible items on screen decode FIRST.
    pending: VecDeque<ThumbRequest>,
    in_flight: HashSet<i64>,
    shutdown: bool,
}

/// Low-RAM bounded thumbnail generator (2 worker threads max, disk-cached JPEG thumbnails).
pub struct ThumbnailPool {
    cache_dir: PathBuf,
    state: Arc<(Mutex<QueueState>, Condvar)>,
    results: Arc<Mutex<Vec<ThumbReady>>>,
}

impl ThumbnailPool {
    pub fn new() -> Self {
        let cache_base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
        let new_cache_root = cache_base.join("locket");
        let legacy_cache_root = cache_base.join("media-viewer");
        if !new_cache_root.exists() && legacy_cache_root.exists() {
            let _ = std::fs::rename(&legacy_cache_root, &new_cache_root);
        }
        let cache_dir = new_cache_root.join("thumbs");
        let _ = std::fs::create_dir_all(&cache_dir);

        let state = Arc::new((
            Mutex::new(QueueState {
                pending: VecDeque::new(),
                in_flight: HashSet::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let results = Arc::new(Mutex::new(Vec::new()));

        // Use at most 2 workers so 2 GB RAM / low-core CPUs stay cool and UI stays smooth.
        let worker_count = 2usize;
        for _ in 0..worker_count {
            let state_cl = Arc::clone(&state);
            let results_cl = Arc::clone(&results);
            let dir_cl = cache_dir.clone();
            thread::spawn(move || worker_loop(state_cl, results_cl, dir_cl));
        }

        Self {
            cache_dir,
            state,
            results,
        }
    }

    pub fn thumb_cache_path(&self, path: &str, modified_ts: i64) -> PathBuf {
        thumb_path_for(&self.cache_dir, path, modified_ts)
    }

    pub fn enqueue(&self, req: ThumbRequest) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap();
        if st.in_flight.contains(&req.item_id) {
            return;
        }
        st.in_flight.insert(req.item_id);
        // Push to front (LIFO) so items currently entering viewport load immediately.
        st.pending.push_front(req);
        // Bound queue size so rapid scrolling over 50k items never accumulates stale work.
        while st.pending.len() > 96 {
            if let Some(dropped) = st.pending.pop_back() {
                st.in_flight.remove(&dropped.item_id);
            }
        }
        cvar.notify_one();
    }

    pub fn drain_ready(&self) -> Vec<ThumbReady> {
        let mut out = self.results.lock().unwrap();
        std::mem::take(&mut *out)
    }
}

impl Drop for ThumbnailPool {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap();
        st.shutdown = true;
        cvar.notify_all();
    }
}

pub fn default_thumb_path(path: &str, modified_ts: i64) -> PathBuf {
    let cache_dir = dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("locket")
        .join("thumbs");
    thumb_path_for(&cache_dir, path, modified_ts)
}

fn thumb_path_for(cache_dir: &Path, path: &str, modified_ts: i64) -> PathBuf {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    modified_ts.hash(&mut h);
    let key = h.finish();
    cache_dir.join(format!("{key:016x}.jpg"))
}

fn worker_loop(
    state: Arc<(Mutex<QueueState>, Condvar)>,
    results: Arc<Mutex<Vec<ThumbReady>>>,
    cache_dir: PathBuf,
) {
    loop {
        let req = {
            let (lock, cvar) = &*state;
            let mut st = lock.lock().unwrap();
            while st.pending.is_empty() && !st.shutdown {
                st = cvar.wait(st).unwrap();
            }
            if st.shutdown {
                return;
            }
            st.pending.pop_front()
        };

        let Some(req) = req else {
            continue;
        };

        let out_path = thumb_path_for(&cache_dir, &req.path, req.modified_ts);
        let mut duration_secs = None;

        let ok = if out_path.exists() {
            if req.kind == MediaKind::Video {
                duration_secs = probe_video_duration(&req.path);
            }
            true
        } else {
            match req.kind {
                MediaKind::Image | MediaKind::Gif => {
                    generate_image_thumb(Path::new(&req.path), &out_path)
                }
                MediaKind::Video => {
                    duration_secs = probe_video_duration(&req.path);
                    generate_video_thumb(Path::new(&req.path), &out_path, duration_secs)
                }
            }
        };

        {
            let (lock, _) = &*state;
            let mut st = lock.lock().unwrap();
            st.in_flight.remove(&req.item_id);
        }

        if ok {
            let mut res = results.lock().unwrap();
            res.push(ThumbReady {
                item_id: req.item_id,
                thumb_path: out_path,
                duration_secs,
            });
        }
    }
}

fn generate_image_thumb(src: &Path, dst: &Path) -> bool {
    let Ok(reader) = image::ImageReader::open(src) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    let Ok(img) = reader.decode() else {
        return false;
    };

    // Center-crop square thumbnail (matching the clean edge-to-edge timeline grid).
    let square = img.resize_to_fill(THUMB_SIZE, THUMB_SIZE, FilterType::Triangle);
    let rgb = square.to_rgb8();

    let tmp = dst.with_extension("tmp.jpg");
    if rgb
        .save_with_format(&tmp, image::ImageFormat::Jpeg)
        .is_err()
    {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    std::fs::rename(&tmp, dst).is_ok()
}

/// Uses fast input seeking (`-ss` BEFORE `-i`) so even a 10 GB video generates a
/// square thumbnail in milliseconds without reading the full file.
fn generate_video_thumb(src: &Path, dst: &Path, duration: Option<f64>) -> bool {
    let seek_secs = match duration {
        Some(d) if d > 6.0 => 2.0,
        Some(d) if d > 1.0 => d * 0.25,
        _ => 0.0,
    };

    let tmp = dst.with_extension("tmp.jpg");
    let vf = format!(
        "scale={0}:{0}:force_original_aspect_ratio=increase,crop={0}:{0}",
        THUMB_SIZE
    );

    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-ss",
            &format!("{seek_secs:.2}"),
            "-i",
        ])
        .arg(src)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &vf,
            "-q:v",
            "4",
            "-f",
            "image2",
        ])
        .arg(&tmp)
        .status();

    let ok = status.map(|s| s.success()).unwrap_or(false) && tmp.exists();
    if ok {
        std::fs::rename(&tmp, dst).is_ok()
    } else {
        let _ = std::fs::remove_file(&tmp);
        // Fallback: retry at 0.0s in case keyframe seek overshot a very short clip.
        if seek_secs > 0.0 {
            let status2 = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(src)
                .args(["-frames:v", "1", "-vf", &vf, "-q:v", "4", "-f", "image2"])
                .arg(&tmp)
                .status();
            if status2.map(|s| s.success()).unwrap_or(false) && tmp.exists() {
                return std::fs::rename(&tmp, dst).is_ok();
            }
            let _ = std::fs::remove_file(&tmp);
        }
        false
    }
}

pub fn probe_video_duration(path: &str) -> Option<f64> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&output.stdout);
    s.trim().parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0)
}
