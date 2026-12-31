use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, Result};

use crate::model::{FolderRecord, MediaItem, MediaKind, SortField, SubtitlePref, ThemeMode};

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open_default() -> Result<Self> {
        let path = Self::default_db_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Self::open(&path)
    }

    pub fn default_db_path() -> PathBuf {
        let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
        let new_dir = base.join("locket");
        let legacy_dir = base.join("media-viewer");
        if !new_dir.exists() && legacy_dir.exists() {
            let _ = std::fs::rename(&legacy_dir, &new_dir);
        }
        new_dir.join("library.db")
    }

    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "cache_size", -2000)?; // ~2 MB SQLite page cache for low RAM

        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS folders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                added_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS media_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                path TEXT NOT NULL UNIQUE,
                file_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                modified_ts INTEGER NOT NULL,
                duration_secs REAL,
                hearts INTEGER NOT NULL DEFAULT 0 CHECK (hearts >= 0),
                caption TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_media_folder ON media_items(folder_id);
            CREATE INDEX IF NOT EXISTS idx_media_hearts ON media_items(hearts DESC, modified_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_media_date ON media_items(modified_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_media_size ON media_items(size_bytes DESC);

            CREATE TABLE IF NOT EXISTS video_subtitles (
                media_id INTEGER PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
                path TEXT,
                visible INTEGER NOT NULL DEFAULT 1,
                selected_sid INTEGER
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;
        // Safe migration for existing databases created before `selected_sid` existed.
        let _ = self
            .conn
            .execute("ALTER TABLE video_subtitles ADD COLUMN selected_sid INTEGER", []);
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .ok()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_theme(&self) -> ThemeMode {
        self.get_setting("theme")
            .map(|v| ThemeMode::from_str(&v))
            .unwrap_or(ThemeMode::Light)
    }

    pub fn set_theme(&self, theme: ThemeMode) -> Result<()> {
        self.set_setting("theme", theme.as_str())
    }

    pub fn get_show_caption(&self) -> bool {
        self.get_setting("show_caption")
            .map(|v| v != "0")
            .unwrap_or(true)
    }

    pub fn set_show_caption(&self, show: bool) -> Result<()> {
        self.set_setting("show_caption", if show { "1" } else { "0" })
    }

    pub fn add_folder(&self, path: &Path) -> Result<i64> {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let path_str = canonical.to_string_lossy().to_string();
        let name = canonical
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path_str.clone());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        self.conn.execute(
            "INSERT OR IGNORE INTO folders (path, name, added_at) VALUES (?1, ?2, ?3)",
            params![path_str, name, now],
        )?;

        self.conn.query_row(
            "SELECT id FROM folders WHERE path = ?1",
            params![path_str],
            |row| row.get(0),
        )
    }

    pub fn remove_folder(&self, folder_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM folders WHERE id = ?1", params![folder_id])?;
        Ok(())
    }

    pub fn list_folders(&self) -> Result<Vec<FolderRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.path, f.name,
                    COUNT(m.id) AS cnt,
                    COALESCE(SUM(CASE WHEN m.kind = 'image' THEN 1 ELSE 0 END), 0) AS img_cnt,
                    COALESCE(SUM(CASE WHEN m.kind IN ('video', 'gif') THEN 1 ELSE 0 END), 0) AS vid_cnt
             FROM folders f
             LEFT JOIN media_items m ON m.folder_id = f.id
             GROUP BY f.id
             ORDER BY f.added_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(FolderRecord {
                id: row.get(0)?,
                path: row.get(1)?,
                name: row.get(2)?,
                item_count: row.get(3)?,
                image_count: row.get(4)?,
                video_count: row.get(5)?,
            })
        })?;
        rows.collect()
    }

    pub fn list_media(
        &self,
        folder_id: Option<i64>,
        sort: SortField,
        desc: bool,
    ) -> Result<Vec<MediaItem>> {
        let dir = if desc { "DESC" } else { "ASC" };
        let order_clause = match sort {
            SortField::Hearts => format!("hearts {dir}, modified_ts DESC, id DESC"),
            SortField::Date => format!("modified_ts {dir}, id {dir}"),
            SortField::Size => format!("size_bytes {dir}, modified_ts DESC, id DESC"),
        };

        let sql = if folder_id.is_some() {
            format!(
                "SELECT id, folder_id, path, file_name, kind, size_bytes, modified_ts, duration_secs, hearts, caption
                 FROM media_items
                 WHERE folder_id = ?1
                 ORDER BY {order_clause}"
            )
        } else {
            format!(
                "SELECT id, folder_id, path, file_name, kind, size_bytes, modified_ts, duration_secs, hearts, caption
                 FROM media_items
                 ORDER BY {order_clause}"
            )
        };

        let mut stmt = self.conn.prepare(&sql)?;
        let mapper = |row: &rusqlite::Row<'_>| -> Result<MediaItem> {
            let kind_str: String = row.get(4)?;
            Ok(MediaItem {
                id: row.get(0)?,
                folder_id: row.get(1)?,
                path: row.get(2)?,
                file_name: row.get(3)?,
                kind: MediaKind::from_str(&kind_str),
                size_bytes: row.get(5)?,
                modified_ts: row.get(6)?,
                duration_secs: row.get(7)?,
                hearts: row.get(8)?,
                caption: row.get(9)?,
            })
        };

        if let Some(fid) = folder_id {
            let rows = stmt.query_map(params![fid], mapper)?;
            rows.collect()
        } else {
            let rows = stmt.query_map([], mapper)?;
            rows.collect()
        }
    }

    /// Looks up already-indexed `MediaItem` records by exact path so opening files
    /// from the file manager or CLI preserves existing hearts, captions, and subtitles.
    pub fn get_media_by_paths(&self, paths: &[String]) -> HashMap<String, MediaItem> {
        let mut out = HashMap::new();
        if paths.is_empty() {
            return out;
        }
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, folder_id, path, file_name, kind, size_bytes, modified_ts, duration_secs, hearts, caption
             FROM media_items
             WHERE path = ?1",
        ) else {
            return out;
        };
        for p in paths {
            if let Ok(item) = stmt.query_row(params![p], |row| {
                let kind_str: String = row.get(4)?;
                Ok(MediaItem {
                    id: row.get(0)?,
                    folder_id: row.get(1)?,
                    path: row.get(2)?,
                    file_name: row.get(3)?,
                    kind: MediaKind::from_str(&kind_str),
                    size_bytes: row.get(5)?,
                    modified_ts: row.get(6)?,
                    duration_secs: row.get(7)?,
                    hearts: row.get(8)?,
                    caption: row.get(9)?,
                })
            }) {
                out.insert(item.path.clone(), item);
            }
        }
        out
    }

    pub fn set_hearts(&self, item_id: i64, hearts: i64) -> Result<i64> {
        let clamped = hearts.max(0);
        if item_id <= 0 {
            return Ok(clamped);
        }
        self.conn.execute(
            "UPDATE media_items SET hearts = ?1 WHERE id = ?2",
            params![clamped, item_id],
        )?;
        Ok(clamped)
    }

    pub fn set_caption(&self, item_id: i64, caption: &str) -> Result<()> {
        if item_id <= 0 {
            return Ok(());
        }
        self.conn.execute(
            "UPDATE media_items SET caption = ?1 WHERE id = ?2",
            params![caption, item_id],
        )?;
        Ok(())
    }

    /// Returns the remembered subtitle choice, or the default when none was saved.
    pub fn get_subtitle(&self, item_id: i64) -> SubtitlePref {
        if item_id <= 0 {
            return SubtitlePref::default();
        }
        self.conn
            .query_row(
                "SELECT path, visible, selected_sid FROM video_subtitles WHERE media_id = ?1",
                params![item_id],
                |row| {
                    Ok(SubtitlePref {
                        path: row.get(0)?,
                        visible: row.get(1)?,
                        selected_sid: row.get(2)?,
                    })
                },
            )
            .unwrap_or_default()
    }

    pub fn set_subtitle(&self, item_id: i64, pref: &SubtitlePref) -> Result<()> {
        if item_id <= 0 {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO video_subtitles (media_id, path, visible, selected_sid) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(media_id) DO UPDATE SET
                path = excluded.path,
                visible = excluded.visible,
                selected_sid = excluded.selected_sid",
            params![item_id, pref.path, pref.visible, pref.selected_sid],
        )?;
        Ok(())
    }

    pub fn set_duration(&self, item_id: i64, duration_secs: f64) -> Result<()> {
        self.conn.execute(
            "UPDATE media_items SET duration_secs = ?1 WHERE id = ?2",
            params![duration_secs, item_id],
        )?;
        Ok(())
    }

    /// Reconciles scanned files for a single folder in a transaction, preserving
    /// existing `hearts`, `caption`, and cached `duration_secs` for unchanged paths.
    pub fn sync_folder_entries(
        &mut self,
        folder_id: i64,
        entries: &[ScannedEntry],
    ) -> Result<SyncStats> {
        let tx = self.conn.transaction()?;
        let mut existing_paths: HashSet<String> = HashSet::new();
        {
            let mut stmt =
                tx.prepare("SELECT path FROM media_items WHERE folder_id = ?1")?;
            let rows = stmt.query_map(params![folder_id], |r| r.get::<_, String>(0))?;
            for p in rows {
                existing_paths.insert(p?);
            }
        }

        let mut seen_paths: HashSet<String> = HashSet::with_capacity(entries.len());
        let mut added = 0usize;
        let mut updated = 0usize;

        {
            let mut upsert = tx.prepare(
                "INSERT INTO media_items (folder_id, path, file_name, kind, size_bytes, modified_ts)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET
                    folder_id = excluded.folder_id,
                    file_name = excluded.file_name,
                    kind = excluded.kind,
                    size_bytes = excluded.size_bytes,
                    modified_ts = excluded.modified_ts",
            )?;

            for entry in entries {
                if existing_paths.contains(&entry.path) {
                    updated += 1;
                } else {
                    added += 1;
                }
                seen_paths.insert(entry.path.clone());
                upsert.execute(params![
                    folder_id,
                    entry.path,
                    entry.file_name,
                    entry.kind.as_str(),
                    entry.size_bytes,
                    entry.modified_ts,
                ])?;
            }
        }

        let mut removed = 0usize;
        {
            let mut del =
                tx.prepare("DELETE FROM media_items WHERE folder_id = ?1 AND path = ?2")?;
            for old_path in existing_paths.difference(&seen_paths) {
                del.execute(params![folder_id, old_path])?;
                removed += 1;
            }
        }

        tx.commit()?;
        Ok(SyncStats {
            added,
            updated,
            removed,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ScannedEntry {
    pub path: String,
    pub file_name: String,
    pub kind: MediaKind,
    pub size_bytes: i64,
    pub modified_ts: i64,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SyncStats {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}
