mod db;
mod model;
mod mpv_ffi;
mod scanner;
mod search;
mod thumbs;
mod ui;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;

const APP_ID: &str = "io.local.Locket";
const STYLE_CSS: &str = include_str!("../resources/style.css");

fn main() {
    let mut flags = gtk4::gio::ApplicationFlags::HANDLES_OPEN;
    if std::env::var_os("SNAP").is_some() {
        flags |= gtk4::gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = gtk4::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();

    let controller_slot: Rc<RefCell<Option<ui::window::AppController>>> =
        Rc::new(RefCell::new(None));

    app.connect_startup(|_| {
        // Ensure C numeric locale before any libmpv call.
        unsafe {
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        }

        let provider = gtk4::CssProvider::new();
        provider.load_from_string(STYLE_CSS);
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            let icon_theme = gtk4::IconTheme::for_display(&display);
            if let Some(data_dir) = dirs::data_local_dir() {
                icon_theme.add_search_path(data_dir.join("icons"));
            }
        }
        gtk4::Window::set_default_icon_name(APP_ID);
    });

    {
        let slot = Rc::clone(&controller_slot);
        app.connect_activate(move |app| {
            let ctrl = {
                let mut guard = slot.borrow_mut();
                guard
                    .get_or_insert_with(|| ui::window::AppController::build(app))
                    .clone()
            };
            ctrl.window().present();
        });
    }

    {
        let slot = Rc::clone(&controller_slot);
        app.connect_open(move |app, files, _hint| {
            let ctrl = {
                let mut guard = slot.borrow_mut();
                guard
                    .get_or_insert_with(|| ui::window::AppController::build(app))
                    .clone()
            };
            ctrl.window().present();
            let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
            if !paths.is_empty() {
                ctrl.open_external_paths(&paths);
            }
        });
    }

    app.run();
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::db::Database;
    use crate::model::{MediaFilter, MediaKind, SearchScope, SortField, SubtitlePref, ThemeMode};
    use crate::scanner::sync_folders_in_db;
    use crate::search::fuzzy_filter_indices;

    #[test]
    fn media_filter_treats_gifs_as_videos() {
        assert!(MediaFilter::All.matches(MediaKind::Image));
        assert!(MediaFilter::All.matches(MediaKind::Gif));
        assert!(MediaFilter::All.matches(MediaKind::Video));

        assert!(MediaFilter::Images.matches(MediaKind::Image));
        assert!(!MediaFilter::Images.matches(MediaKind::Gif));
        assert!(!MediaFilter::Images.matches(MediaKind::Video));

        assert!(!MediaFilter::Videos.matches(MediaKind::Image));
        assert!(MediaFilter::Videos.matches(MediaKind::Gif));
        assert!(MediaFilter::Videos.matches(MediaKind::Video));
    }

    #[test]
    fn subtitles_save_replace_remove_and_clean_up() {
        let root = std::env::temp_dir().join(format!("locket_subs_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let videos = root.join("videos");
        std::fs::create_dir_all(&videos).unwrap();
        std::fs::write(videos.join("a.mp4"), b"a").unwrap();
        std::fs::write(videos.join("b.mp4"), b"b").unwrap();
        let db_path = root.join("test.db");

        let folder_id = Database::open(&db_path).unwrap().add_folder(&videos).unwrap();
        sync_folders_in_db(&db_path, None).unwrap();

        // Simulate a library created before subtitles existed.
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE video_subtitles")
            .unwrap();
        let db = Database::open(&db_path).unwrap();
        let items = db.list_media(None, SortField::Date, true).unwrap();
        assert_eq!(items.len(), 2);
        let (a, b) = (items[0].id, items[1].id);
        assert_eq!(db.get_subtitle(a), SubtitlePref::default());

        let first = SubtitlePref {
            path: Some("/subs/my film: één.srt".into()),
            visible: true,
            selected_sid: None,
        };
        db.set_subtitle(a, &first).unwrap();
        assert_eq!(db.get_subtitle(a), first);
        assert_eq!(db.get_subtitle(b), SubtitlePref::default());

        let second = SubtitlePref {
            path: Some("/subs/other.vtt".into()),
            visible: false,
            selected_sid: Some(2),
        };
        db.set_subtitle(a, &second).unwrap();
        sync_folders_in_db(&db_path, None).unwrap();
        assert_eq!(db.get_subtitle(a), second);

        // Embedded track selection persists even without an external subtitle path.
        let embedded_only = SubtitlePref {
            path: None,
            visible: true,
            selected_sid: Some(5),
        };
        db.set_subtitle(a, &embedded_only).unwrap();
        assert_eq!(db.get_subtitle(a), embedded_only);

        // Explicit Off state (selected_sid = Some(0)) persists.
        let disabled = SubtitlePref {
            path: None,
            visible: false,
            selected_sid: Some(0),
        };
        db.set_subtitle(a, &disabled).unwrap();
        assert_eq!(db.get_subtitle(a), disabled);

        db.set_subtitle(a, &SubtitlePref::default()).unwrap();
        assert_eq!(db.get_subtitle(a).path, None);
        assert_eq!(db.get_subtitle(a).selected_sid, None);

        // Removing the folder removes its subtitle links too.
        db.set_subtitle(b, &second).unwrap();
        db.remove_folder(folder_id).unwrap();
        assert_eq!(db.get_subtitle(b), SubtitlePref::default());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn subtitle_track_display_labels() {
        use crate::model::SubtitleTrack;

        let t1 = SubtitleTrack {
            id: 1,
            title: None,
            lang: Some("eng".into()),
            external: false,
            external_filename: None,
            selected: true,
        };
        assert_eq!(t1.display_label(), "Track 1 [eng]");

        let t2 = SubtitleTrack {
            id: 2,
            title: Some("SDH".into()),
            lang: Some("eng".into()),
            external: false,
            external_filename: None,
            selected: false,
        };
        assert_eq!(t2.display_label(), "SDH [eng]");

        let t3 = SubtitleTrack {
            id: 39,
            title: None,
            lang: None,
            external: true,
            external_filename: Some("/home/user/movie.en.srt".into()),
            selected: false,
        };
        assert_eq!(t3.display_label(), "movie.en.srt");
    }

    #[test]
    fn end_to_end_library_sync_sort_hearts_caption_and_fuzzy_search() {
        let tmp_root = std::env::temp_dir().join(format!(
            "media_viewer_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_root);
        let dir_a = tmp_root.join("vacation");
        let dir_b = tmp_root.join("clips/nested");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        // Create tiny test files of different sizes and types.
        std::fs::write(dir_a.join("sunset_beach.jpg"), vec![1u8; 400]).unwrap();
        std::fs::write(dir_a.join("dog_blanket.png"), vec![2u8; 1200]).unwrap();
        std::fs::write(dir_b.join("funny_cat.gif"), vec![3u8; 200]).unwrap();
        std::fs::write(dir_b.join("roadtrip_4k.mp4"), vec![4u8; 5000]).unwrap();
        std::fs::write(dir_a.join("notes.txt"), b"ignored").unwrap();

        let db_path: PathBuf = tmp_root.join("test.db");
        {
            let db = Database::open(&db_path).unwrap();
            assert_eq!(db.get_theme(), ThemeMode::Light);
            db.set_theme(ThemeMode::Dark).unwrap();
            assert_eq!(db.get_theme(), ThemeMode::Dark);

            db.add_folder(&dir_a).unwrap();
            db.add_folder(&tmp_root.join("clips")).unwrap();
        }

        let stats = sync_folders_in_db(&db_path, None).unwrap();
        assert_eq!(stats.added, 4);
        assert_eq!(stats.removed, 0);

        let db = Database::open(&db_path).unwrap();
        let items = db.list_media(None, SortField::Size, true).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].file_name, "roadtrip_4k.mp4"); // largest

        // Hearts clamping & sorting by hearts.
        let dog = items.iter().find(|i| i.file_name == "dog_blanket.png").unwrap();
        let sunset = items.iter().find(|i| i.file_name == "sunset_beach.jpg").unwrap();
        assert_eq!(db.set_hearts(dog.id, 5).unwrap(), 5);
        assert_eq!(db.set_hearts(sunset.id, -3).unwrap(), 0); // clamped >= 0
        db.set_caption(sunset.id, "Golden hour in Norway fjord").unwrap();

        let by_hearts = db.list_media(None, SortField::Hearts, true).unwrap();
        assert_eq!(by_hearts[0].file_name, "dog_blanket.png");
        assert_eq!(by_hearts[0].hearts, 5);

        // Fuzzy search: caption-only vs filename-only.
        let cap_hits = fuzzy_filter_indices(&by_hearts, "norwy fjrd", SearchScope::Caption);
        assert_eq!(cap_hits.len(), 1);
        assert_eq!(by_hearts[cap_hits[0]].file_name, "sunset_beach.jpg");

        let name_hits = fuzzy_filter_indices(&by_hearts, "norwy fjrd", SearchScope::Name);
        assert!(name_hits.is_empty());

        let name_hits2 = fuzzy_filter_indices(&by_hearts, "rdtrp", SearchScope::Name);
        assert_eq!(name_hits2.len(), 1);
        assert_eq!(by_hearts[name_hits2[0]].file_name, "roadtrip_4k.mp4");

        // Re-sync after deleting one file preserves existing hearts & captions!
        std::fs::remove_file(dir_b.join("funny_cat.gif")).unwrap();
        let stats2 = sync_folders_in_db(&db_path, None).unwrap();
        assert_eq!(stats2.removed, 1);

        let after_resync = db.list_media(None, SortField::Hearts, true).unwrap();
        assert_eq!(after_resync.len(), 3);
        assert_eq!(after_resync[0].hearts, 5);
        let sunset_after = after_resync
            .iter()
            .find(|i| i.file_name == "sunset_beach.jpg")
            .unwrap();
        assert_eq!(sunset_after.caption, "Golden hour in Norway fjord");

        // DB path lookup enriches known items and ignores unknown paths.
        let lookup = db.get_media_by_paths(&[
            sunset_after.path.clone(),
            "/nonexistent/external.jpg".to_string(),
        ]);
        assert_eq!(lookup.len(), 1);
        let hit = lookup.get(&sunset_after.path).unwrap();
        assert_eq!(hit.id, sunset_after.id);
        assert_eq!(hit.caption, "Golden hour in Norway fjord");

        // Ephemeral item_id <= 0 guards do not fail.
        assert_eq!(db.set_hearts(0, 3).unwrap(), 3);
        db.set_caption(0, "ignored").unwrap();
        db.set_subtitle(0, &SubtitlePref::default()).unwrap();
        assert_eq!(db.get_subtitle(0), SubtitlePref::default());

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn scan_siblings_is_non_recursive_and_sorted() {
        use crate::scanner::scan_siblings;

        let root = std::env::temp_dir().join(format!("locket_siblings_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();

        std::fs::write(root.join("zebra.mp4"), b"z").unwrap();
        std::fs::write(root.join("Alpha.jpg"), b"a").unwrap();
        std::fs::write(root.join("anim.gif"), b"g").unwrap();
        std::fs::write(root.join("readme.txt"), b"txt").unwrap();
        std::fs::write(nested.join("hidden.png"), b"n").unwrap();

        let siblings = scan_siblings(&root);
        let names: Vec<&str> = siblings.iter().map(|e| e.file_name.as_str()).collect();
        assert_eq!(names, vec!["Alpha.jpg", "anim.gif", "zebra.mp4"]);

        let _ = std::fs::remove_dir_all(&root);
    }
}

