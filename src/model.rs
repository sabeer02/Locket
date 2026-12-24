use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Gif,
    Video,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Image => "image",
            MediaKind::Gif => "gif",
            MediaKind::Video => "video",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "gif" => MediaKind::Gif,
            "video" => MediaKind::Video,
            _ => MediaKind::Image,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "bmp" | "tif" | "tiff" | "avif" => {
                Some(MediaKind::Image)
            }
            "gif" => Some(MediaKind::Gif),
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "3gp" | "ts"
            | "mpg" | "mpeg" | "ogv" => Some(MediaKind::Video),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FolderRecord {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub item_count: i64,
    pub image_count: i64,
    pub video_count: i64,
}

#[derive(Debug, Clone)]
pub struct MediaItem {
    pub id: i64,
    pub folder_id: i64,
    pub path: String,
    pub file_name: String,
    pub kind: MediaKind,
    pub size_bytes: i64,
    pub modified_ts: i64,
    pub duration_secs: Option<f64>,
    pub hearts: i64,
    pub caption: String,
}

/// Remembered subtitle choice for one video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitlePref {
    /// Subtitle file the user picked, if any.
    pub path: Option<String>,
    pub visible: bool,
}

impl Default for SubtitlePref {
    fn default() -> Self {
        Self {
            path: None,
            visible: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Date,
    Hearts,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    All,
    Name,
    Caption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFilter {
    All,
    Images,
    /// Videos includes both Video files and GIFs.
    Videos,
}

impl MediaFilter {
    pub fn matches(self, kind: MediaKind) -> bool {
        match self {
            MediaFilter::All => true,
            MediaFilter::Images => kind == MediaKind::Image,
            MediaFilter::Videos => matches!(kind, MediaKind::Video | MediaKind::Gif),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "dark" => ThemeMode::Dark,
            _ => ThemeMode::Light,
        }
    }
}

pub fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".to_string();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn format_size(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}
