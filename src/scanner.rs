use std::path::Path;
use std::time::UNIX_EPOCH;

use walkdir::WalkDir;

use crate::db::{Database, ScannedEntry, SyncStats};
use crate::model::MediaKind;

/// Recursively scans a root folder for supported photo, GIF, and video files.
/// Only reads directory metadata (never reads file contents, so 10 GB videos scan instantaneously).
pub fn scan_directory(root: &Path) -> Vec<ScannedEntry> {
    let mut entries = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(kind) = MediaKind::from_path(path) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let modified_ts = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        entries.push(ScannedEntry {
            path: path.to_string_lossy().to_string(),
            file_name,
            kind,
            size_bytes: meta.len() as i64,
            modified_ts,
        });
    }
    entries
}

/// Syncs either a single folder or all added root folders against disk.
pub fn sync_folders_in_db(db_path: &Path, target_folder_id: Option<i64>) -> Result<SyncStats, String> {
    let mut db = Database::open(db_path).map_err(|e| e.to_string())?;
    let folders = db.list_folders().map_err(|e| e.to_string())?;
    let mut total = SyncStats::default();

    for folder in folders {
        if let Some(tid) = target_folder_id {
            if folder.id != tid {
                continue;
            }
        }
        let root = Path::new(&folder.path);
        if !root.exists() {
            continue;
        }
        let entries = scan_directory(root);
        let stats = db
            .sync_folder_entries(folder.id, &entries)
            .map_err(|e| e.to_string())?;
        total.added += stats.added;
        total.updated += stats.updated;
        total.removed += stats.removed;
    }

    Ok(total)
}
