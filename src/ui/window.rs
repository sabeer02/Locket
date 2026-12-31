use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use lru::LruCache;

use crate::db::{Database, SyncStats};
use crate::model::{
    format_duration, MediaFilter, MediaItem, MediaKind, SearchScope, SortField, ThemeMode,
};
use crate::scanner::{scan_siblings, scanned_entry_for_file, sync_folders_in_db};
use crate::search::fuzzy_filter_indices;
use crate::thumbs::{ThumbRequest, ThumbnailPool};
use crate::ui::lightbox::{LightboxCallbacks, LightboxView};
use crate::ui::media_object::MediaGObject;

const PAGE_CHUNK: usize = 120;
const THUMB_TILE_PX: i32 = 200;
const MAX_CACHED_TEXTURES: usize = 180; // ~45 MB max decoded thumbnail RAM budget
const DEFAULT_WINDOW_WIDTH: i32 = 1280;
const MIN_SIDEBAR_PX: i32 = 200;

struct TileWidgets {
    picture: gtk4::Picture,
    heart_badge: gtk4::Label,
    media_badge: gtk4::Label,
    bound_item_id: Cell<i64>,
}

#[derive(Clone)]
pub struct AppController {
    window: gtk4::ApplicationWindow,
    db: Rc<RefCell<Database>>,
    thumb_pool: Rc<ThumbnailPool>,
    tex_cache: Rc<RefCell<LruCache<i64, gdk::Texture>>>,
    active_tiles: Rc<RefCell<Vec<Rc<TileWidgets>>>>,

    // UI handles
    body_paned: gtk4::Paned,
    sidebar: gtk4::Box,
    sidebar_expand_bar: gtk4::Button,
    last_sidebar_width: Rc<Cell<i32>>,
    folders_box: gtk4::Box,
    all_media_btn: gtk4::Button,
    all_count_label: gtk4::Label,
    images_filter_btn: gtk4::Button,
    images_count_label: gtk4::Label,
    videos_filter_btn: gtk4::Button,
    videos_count_label: gtk4::Label,

    search_entry: gtk4::Entry,
    search_scope_btn: gtk4::Button,

    sort_menu_btn: gtk4::MenuButton,
    sort_popover: gtk4::Popover,
    sort_opt_date: gtk4::Button,
    sort_opt_size: gtk4::Button,
    sort_dir_btn: gtk4::Button,
    heart_sort_btn: gtk4::Button,

    sync_btn: gtk4::Button,
    theme_btn: gtk4::Button,
    status_label: gtk4::Label,

    content_stack: gtk4::Stack,
    empty_title: gtk4::Label,
    empty_subtitle: gtk4::Label,
    empty_add_btn: gtk4::Button,
    grid_scroll: gtk4::ScrolledWindow,
    grid_store: gio::ListStore,
    load_more_btn: gtk4::Button,
    lightbox: Rc<RefCell<Option<LightboxView>>>,

    // App state
    selected_folder: Rc<Cell<Option<i64>>>,
    all_media_collapsed: Rc<Cell<bool>>,
    expanded_folders: Rc<RefCell<HashSet<i64>>>,
    folders_toggle_all_btn: gtk4::Button,
    media_filter: Rc<Cell<MediaFilter>>,
    sort_field: Rc<Cell<SortField>>,
    base_sort_field: Rc<Cell<SortField>>,
    sort_desc: Rc<Cell<bool>>,
    search_scope: Rc<Cell<SearchScope>>,
    theme: Rc<Cell<ThemeMode>>,
    all_items: Rc<RefCell<Vec<MediaItem>>>,
    filtered_indices: Rc<RefCell<Vec<usize>>>,
    visible_count: Rc<Cell<usize>>,
    syncing: Rc<Cell<bool>>,
    sync_result: Arc<Mutex<Option<Result<SyncStats, String>>>>,
}

impl AppController {
    pub fn build(app: &gtk4::Application) -> Self {
        let db = Database::open_default().expect("Failed to open local SQLite library");
        let initial_theme = db.get_theme();
        let initial_caption_vis = db.get_show_caption();

        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Locket")
            .icon_name("io.local.Locket")
            .default_width(DEFAULT_WINDOW_WIDTH)
            .default_height(800)
            .build();

        // Clean HeaderBar with Locket title (no squircle badge inside app).
        let header_title = gtk4::Label::new(Some("Locket"));
        header_title.add_css_class("app-title-label");

        let headerbar = gtk4::HeaderBar::new();
        headerbar.set_show_title_buttons(true);
        headerbar.set_title_widget(Some(&header_title));
        window.set_titlebar(Some(&headerbar));

        // Top-level overlay: child = main app shell, overlay = Lightbox.
        let root_overlay = gtk4::Overlay::new();
        root_overlay.set_hexpand(true);
        root_overlay.set_vexpand(true);

        let main_shell = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        main_shell.set_hexpand(true);
        main_shell.set_vexpand(true);

        // ================= TOP BAR (CENTERED PILL SEARCH) =================
        let topbar = gtk4::CenterBox::new();
        topbar.add_css_class("topbar");

        // Left: Pure backgroundless denim-blue heart mark at ~62% opacity.
        let left_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        left_controls.set_valign(gtk4::Align::Center);
        left_controls.set_margin_start(4);
        let heart_mark_bytes =
            glib::Bytes::from_static(include_bytes!("../../resources/locket_heart_only.svg"));
        if let Ok(tex) = gdk::Texture::from_bytes(&heart_mark_bytes) {
            let heart_img = gtk4::Image::from_paintable(Some(&tex));
            heart_img.set_pixel_size(20);
            heart_img.set_opacity(0.62);
            heart_img.set_tooltip_text(Some("Locket"));
            left_controls.append(&heart_img);
        }
        topbar.set_start_widget(Some(&left_controls));

        // Center: Curvy Pill Search Bar (no lens icon).
        let search_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        search_box.add_css_class("search-box");
        search_box.set_hexpand(false);
        search_box.set_width_request(360);

        let search_entry = gtk4::Entry::new();
        search_entry.add_css_class("search-entry");
        search_entry.set_hexpand(true);
        search_entry.set_placeholder_text(Some("Search name or caption..."));

        let search_scope_btn = gtk4::Button::with_label("All");
        search_scope_btn.add_css_class("scope-btn");
        search_scope_btn.set_width_request(74);
        search_scope_btn.set_tooltip_text(Some("Search scope: All / Name / Caption"));

        search_box.append(&search_entry);
        search_box.append(&search_scope_btn);
        topbar.set_center_widget(Some(&search_box));

        // Right: Sort Dropdown, Direction, Heart Icon, Sync, Theme.
        let right_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);

        let sort_popover = gtk4::Popover::new();
        sort_popover.set_has_arrow(false);
        let sort_menu_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        sort_menu_box.set_margin_top(4);
        sort_menu_box.set_margin_bottom(4);
        sort_menu_box.set_margin_start(4);
        sort_menu_box.set_margin_end(4);
        sort_menu_box.set_width_request(150);

        let sort_opt_date = gtk4::Button::with_label("Date (Default)");
        sort_opt_date.add_css_class("menu-option");
        sort_opt_date.add_css_class("active");
        if let Some(child) = sort_opt_date.child() {
            child.set_halign(gtk4::Align::Start);
        }

        let sort_opt_size = gtk4::Button::with_label("File Size");
        sort_opt_size.add_css_class("menu-option");
        if let Some(child) = sort_opt_size.child() {
            child.set_halign(gtk4::Align::Start);
        }

        sort_menu_box.append(&sort_opt_date);
        sort_menu_box.append(&sort_opt_size);
        sort_popover.set_child(Some(&sort_menu_box));

        let sort_menu_btn = gtk4::MenuButton::builder()
            .label("Sort: Date")
            .popover(&sort_popover)
            .tooltip_text("Sort timeline by Date or File Size")
            .build();
        sort_menu_btn.add_css_class("sort-dropdown");
        sort_menu_btn.set_width_request(112);

        let sort_dir_btn = gtk4::Button::with_label("↓");
        sort_dir_btn.add_css_class("icon-btn");
        sort_dir_btn.set_tooltip_text(Some("Toggle Descending / Ascending"));

        let heart_sort_btn = gtk4::Button::with_label("♥");
        heart_sort_btn.add_css_class("heart-filter-btn");
        heart_sort_btn.set_tooltip_text(Some("Sort by Most Hearts"));

        let sync_btn = gtk4::Button::with_label("↻ Sync");
        sync_btn.add_css_class("pill-btn");
        sync_btn.set_tooltip_text(Some("Manually sync added folders (Ctrl+R)"));

        let theme_btn = gtk4::Button::with_label(match initial_theme {
            ThemeMode::Light => "🌙",
            ThemeMode::Dark => "☀",
        });
        theme_btn.add_css_class("icon-btn");
        theme_btn.set_tooltip_text(Some("Switch Light / Dark theme"));

        right_controls.append(&sort_menu_btn);
        right_controls.append(&sort_dir_btn);
        right_controls.append(&heart_sort_btn);
        right_controls.append(&sync_btn);
        right_controls.append(&theme_btn);
        topbar.set_end_widget(Some(&right_controls));

        // ================= BODY (RESIZABLE EXPLORER + FULL-WIDTH TIMELINE) =================
        let default_sidebar_px = (DEFAULT_WINDOW_WIDTH / 7).max(MIN_SIDEBAR_PX);

        let body_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        body_paned.set_hexpand(true);
        body_paned.set_vexpand(true);
        body_paned.set_wide_handle(true);
        body_paned.set_resize_start_child(false);
        body_paned.set_shrink_start_child(true);
        body_paned.set_resize_end_child(true);
        body_paned.set_shrink_end_child(false);
        body_paned.set_position(default_sidebar_px);

        let sidebar = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        sidebar.add_css_class("sidebar");
        sidebar.set_hexpand_set(true);
        sidebar.set_hexpand(false);
        sidebar.set_vexpand(true);
        sidebar.set_width_request(MIN_SIDEBAR_PX);

        let explorer_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        explorer_header.set_valign(gtk4::Align::Center);
        let sidebar_title = gtk4::Label::new(Some("EXPLORER"));
        sidebar_title.add_css_class("sidebar-title");
        sidebar_title.set_halign(gtk4::Align::Start);
        sidebar_title.set_hexpand(true);

        let add_folder_btn = gtk4::Button::with_label("+");
        add_folder_btn.add_css_class("sidebar-mini-btn");
        add_folder_btn.set_tooltip_text(Some("Add a root media folder"));

        let sidebar_toggle_btn = gtk4::Button::with_label("☰");
        sidebar_toggle_btn.add_css_class("sidebar-mini-btn");
        sidebar_toggle_btn.set_tooltip_text(Some("Collapse Explorer Panel (Ctrl+B)"));

        explorer_header.append(&sidebar_title);
        explorer_header.append(&add_folder_btn);
        explorer_header.append(&sidebar_toggle_btn);

        // Cumulative "All Media" row (collapsed by default).
        let all_media_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let all_chevron_btn = gtk4::Button::with_label("▸");
        all_chevron_btn.add_css_class("folder-chevron-btn");
        all_chevron_btn.set_tooltip_text(Some("Collapse / expand Images & Videos"));

        let (all_media_btn, all_count_label) = make_sidebar_filter_row("All Media", false);
        all_media_btn.set_hexpand(true);
        all_media_btn.add_css_class("active");
        all_media_row.append(&all_chevron_btn);
        all_media_row.append(&all_media_btn);

        // Sub-section under All Media: Images & Videos (collapsed by default).
        let type_sub_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        type_sub_box.add_css_class("sidebar-subsection");
        type_sub_box.set_visible(false);
        let (images_filter_btn, images_count_label) = make_sidebar_filter_row("Images", true);
        let (videos_filter_btn, videos_count_label) = make_sidebar_filter_row("Videos", true);
        videos_filter_btn.set_tooltip_text(Some("Videos and GIFs"));
        type_sub_box.append(&images_filter_btn);
        type_sub_box.append(&videos_filter_btn);

        let folders_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        folders_header.set_margin_top(10);
        let folders_title = gtk4::Label::new(Some("FOLDERS"));
        folders_title.add_css_class("sidebar-title");
        folders_title.set_halign(gtk4::Align::Start);
        folders_title.set_hexpand(true);

        let folders_toggle_all_btn = gtk4::Button::with_label("▸");
        folders_toggle_all_btn.add_css_class("folder-chevron-btn");
        folders_toggle_all_btn.set_tooltip_text(Some("Expand / collapse all folders"));

        folders_header.append(&folders_title);
        folders_header.append(&folders_toggle_all_btn);

        let folders_scroll = gtk4::ScrolledWindow::new();
        folders_scroll.set_vexpand(true);
        folders_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        let folders_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        folders_scroll.set_child(Some(&folders_box));

        let status_label = gtk4::Label::new(Some("Ready"));
        status_label.add_css_class("muted-text");
        status_label.set_halign(gtk4::Align::Start);
        status_label.set_margin_start(6);
        status_label.set_margin_top(4);
        status_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        sidebar.append(&explorer_header);
        sidebar.append(&all_media_row);
        sidebar.append(&type_sub_box);
        sidebar.append(&folders_header);
        sidebar.append(&folders_scroll);
        sidebar.append(&status_label);

        // Main Timeline Area.
        let timeline_overlay = gtk4::Overlay::new();
        timeline_overlay.set_hexpand(true);
        timeline_overlay.set_vexpand(true);

        let content_stack = gtk4::Stack::new();
        content_stack.set_hexpand(true);
        content_stack.set_vexpand(true);

        // Empty State page.
        let empty_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        empty_box.set_halign(gtk4::Align::Center);
        empty_box.set_valign(gtk4::Align::Center);
        let empty_title = gtk4::Label::new(Some("No media folders yet"));
        empty_title.add_css_class("empty-title");
        let empty_subtitle = gtk4::Label::new(Some(
            "Add one or more folders to browse photos, GIFs, and videos.",
        ));
        empty_subtitle.add_css_class("empty-subtitle");
        empty_subtitle.add_css_class("muted-text");
        let empty_add_btn = gtk4::Button::with_label("+ Add Folder");
        empty_add_btn.add_css_class("pill-btn");
        empty_add_btn.add_css_class("active");
        empty_add_btn.set_halign(gtk4::Align::Center);
        empty_add_btn.set_margin_top(6);
        empty_box.append(&empty_title);
        empty_box.append(&empty_subtitle);
        empty_box.append(&empty_add_btn);
        content_stack.add_named(&empty_box, Some("empty"));

        // Grid page.
        let grid_store = gio::ListStore::new::<MediaGObject>();
        let selection_model = gtk4::NoSelection::new(Some(grid_store.clone()));

        let factory = gtk4::SignalListItemFactory::new();
        let grid_view = gtk4::GridView::new(Some(selection_model), Some(factory.clone()));
        grid_view.add_css_class("timeline-grid");
        grid_view.set_single_click_activate(true);
        grid_view.set_hexpand(true);
        grid_view.set_halign(gtk4::Align::Fill);
        grid_view.set_min_columns(2);
        grid_view.set_max_columns(12);
        grid_view.set_enable_rubberband(false);

        let grid_container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        grid_container.set_hexpand(true);
        grid_container.set_vexpand(true);

        let grid_scroll = gtk4::ScrolledWindow::new();
        grid_scroll.set_hexpand(true);
        grid_scroll.set_vexpand(true);
        grid_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        grid_scroll.set_child(Some(&grid_view));

        let load_more_btn = gtk4::Button::with_label("Load more");
        load_more_btn.add_css_class("pill-btn");
        load_more_btn.add_css_class("load-more-btn");
        load_more_btn.set_halign(gtk4::Align::Center);
        load_more_btn.set_visible(false);

        grid_container.append(&grid_scroll);
        grid_container.append(&load_more_btn);
        content_stack.add_named(&grid_container, Some("grid"));

        timeline_overlay.set_child(Some(&content_stack));

        // Small, vertically-centered 50%-opacity expand bar on the left edge (visible when Explorer is collapsed).
        let sidebar_expand_bar = gtk4::Button::with_label("›");
        sidebar_expand_bar.add_css_class("explorer-expand-bar");
        sidebar_expand_bar.set_halign(gtk4::Align::Start);
        sidebar_expand_bar.set_valign(gtk4::Align::Center);
        sidebar_expand_bar.set_tooltip_text(Some("Expand Explorer (Ctrl+B)"));
        sidebar_expand_bar.set_visible(false);
        timeline_overlay.add_overlay(&sidebar_expand_bar);

        // Bottom-right 75% opacity watermark.
        let watermark = gtk4::Label::new(Some("Made With ♥"));
        watermark.add_css_class("watermark");
        watermark.set_halign(gtk4::Align::End);
        watermark.set_valign(gtk4::Align::End);
        watermark.set_can_target(false);
        timeline_overlay.add_overlay(&watermark);

        body_paned.set_start_child(Some(&sidebar));
        body_paned.set_end_child(Some(&timeline_overlay));

        main_shell.append(&topbar);
        main_shell.append(&body_paned);

        root_overlay.set_child(Some(&main_shell));
        window.set_child(Some(&root_overlay));

        let ctrl = Self {
            window: window.clone(),
            db: Rc::new(RefCell::new(db)),
            thumb_pool: Rc::new(ThumbnailPool::new()),
            tex_cache: Rc::new(RefCell::new(LruCache::new(
                NonZeroUsize::new(MAX_CACHED_TEXTURES).unwrap(),
            ))),
            active_tiles: Rc::new(RefCell::new(Vec::new())),
            body_paned,
            sidebar,
            sidebar_expand_bar,
            last_sidebar_width: Rc::new(Cell::new(default_sidebar_px)),
            folders_box,
            all_media_btn,
            all_count_label,
            images_filter_btn,
            images_count_label,
            videos_filter_btn,
            videos_count_label,
            search_entry,
            search_scope_btn,
            sort_menu_btn,
            sort_popover,
            sort_opt_date,
            sort_opt_size,
            sort_dir_btn,
            heart_sort_btn,
            sync_btn,
            theme_btn,
            status_label,
            content_stack,
            empty_title,
            empty_subtitle,
            empty_add_btn,
            grid_scroll,
            grid_store,
            load_more_btn,
            lightbox: Rc::new(RefCell::new(None)),
            selected_folder: Rc::new(Cell::new(None)),
            all_media_collapsed: Rc::new(Cell::new(true)),
            expanded_folders: Rc::new(RefCell::new(HashSet::new())),
            folders_toggle_all_btn: folders_toggle_all_btn.clone(),
            media_filter: Rc::new(Cell::new(MediaFilter::All)),
            sort_field: Rc::new(Cell::new(SortField::Date)),
            base_sort_field: Rc::new(Cell::new(SortField::Date)),
            sort_desc: Rc::new(Cell::new(true)),
            search_scope: Rc::new(Cell::new(SearchScope::All)),
            theme: Rc::new(Cell::new(initial_theme)),
            all_items: Rc::new(RefCell::new(Vec::new())),
            filtered_indices: Rc::new(RefCell::new(Vec::new())),
            visible_count: Rc::new(Cell::new(PAGE_CHUNK)),
            syncing: Rc::new(Cell::new(false)),
            sync_result: Arc::new(Mutex::new(None)),
        };

        // Set initial Explorer width to ~10% of actual window width once mapped & allocated.
        {
            let c_map = ctrl.clone();
            let initialized = Rc::new(Cell::new(false));
            window.connect_map(move |win| {
                if !initialized.replace(true) {
                    let c_idle = c_map.clone();
                    let win_weak = win.downgrade();
                    glib::idle_add_local_once(move || {
                        let w = win_weak
                            .upgrade()
                            .map(|w| w.width())
                            .filter(|&w| w > 0)
                            .unwrap_or(DEFAULT_WINDOW_WIDTH);
                        let target = (w / 10).max(MIN_SIDEBAR_PX);
                        c_idle.last_sidebar_width.set(target);
                        c_idle.body_paned.set_position(target);
                    });
                }
            });
        }

        // Create Lightbox overlay wired back into AppController.
        let lb_callbacks = LightboxCallbacks {
            on_hearts_changed: {
                let c = ctrl.clone();
                Rc::new(move |item_id, hearts| c.on_item_hearts_updated(item_id, hearts))
            },
            on_caption_changed: {
                let c = ctrl.clone();
                Rc::new(move |item_id, caption| c.on_item_caption_updated(item_id, caption))
            },
            on_caption_visibility_changed: {
                let c = ctrl.clone();
                Rc::new(move |vis| {
                    let _ = c.db.borrow().set_show_caption(vis);
                })
            },
            load_subtitle: {
                let c = ctrl.clone();
                Rc::new(move |item_id| c.db.borrow().get_subtitle(item_id))
            },
            on_subtitle_changed: {
                let c = ctrl.clone();
                Rc::new(move |item_id, pref| {
                    if let Err(err) = c.db.borrow().set_subtitle(item_id, pref) {
                        eprintln!("could not save subtitle choice: {err}");
                    }
                })
            },
            on_closed: {
                let c = ctrl.clone();
                Rc::new(move || {
                    if c.sort_field.get() == SortField::Hearts {
                        c.reload_media_from_db();
                    }
                })
            },
        };
        let lb = LightboxView::new(
            window.clone(),
            main_shell.upcast::<gtk4::Widget>(),
            initial_caption_vis,
            lb_callbacks,
        );
        root_overlay.add_overlay(lb.widget());
        *ctrl.lightbox.borrow_mut() = Some(lb);

        // Wire All Media minimize/maximize chevron toggle.
        {
            let collapsed_flag = Rc::clone(&ctrl.all_media_collapsed);
            let sub_ref = type_sub_box.clone();
            all_chevron_btn.connect_clicked(move |btn| {
                let next = !collapsed_flag.get();
                collapsed_flag.set(next);
                sub_ref.set_visible(!next);
                btn.set_label(if next { "▸" } else { "▾" });
            });
        }

        // Wire FOLDERS overall Collapse / Expand All button.
        {
            let c_all = ctrl.clone();
            folders_toggle_all_btn.connect_clicked(move |_| {
                let folders = c_all.db.borrow().list_folders().unwrap_or_default();
                let mut set = c_all.expanded_folders.borrow_mut();
                let any_collapsed = folders.iter().any(|f| !set.contains(&f.id));
                if any_collapsed {
                    for f in &folders {
                        set.insert(f.id);
                    }
                } else {
                    set.clear();
                }
                drop(set);
                c_all.refresh_folders();
            });
        }

        ctrl.apply_theme(initial_theme);
        ctrl.setup_grid_factory(&factory);
        ctrl.wire_events(&sidebar_toggle_btn, &add_folder_btn, &grid_view);
        ctrl.refresh_folders();
        ctrl.reload_media_from_db();

        ctrl
    }

    pub fn window(&self) -> &gtk4::ApplicationWindow {
        &self.window
    }

    /// Opens one or more files (or a directory) passed from the OS file manager or CLI
    /// directly inside the Lightbox, including sibling media files in the same folder
    /// so the user can immediately scroll-to-surf.
    pub fn open_external_paths(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }

        let (entries, target_path) = if paths.len() == 1 {
            let p = &paths[0];
            let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
            if canon.is_dir() {
                (scan_siblings(&canon), None)
            } else if let Some(single) = scanned_entry_for_file(&canon) {
                let siblings = canon
                    .parent()
                    .map(scan_siblings)
                    .unwrap_or_default();
                let target_str = single.path.clone();
                if siblings.iter().any(|e| e.path == target_str) {
                    (siblings, Some(target_str))
                } else {
                    (vec![single], Some(target_str))
                }
            } else {
                return;
            }
        } else {
            let mut list = Vec::new();
            for p in paths {
                let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                if let Some(entry) = scanned_entry_for_file(&canon) {
                    list.push(entry);
                }
            }
            (list, None)
        };

        if entries.is_empty() {
            return;
        }

        let raw_paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
        let known = self.db.borrow().get_media_by_paths(&raw_paths);

        let items: Vec<MediaItem> = entries
            .into_iter()
            .map(|e| {
                if let Some(existing) = known.get(&e.path) {
                    existing.clone()
                } else {
                    MediaItem {
                        id: 0,
                        folder_id: 0,
                        path: e.path,
                        file_name: e.file_name,
                        kind: e.kind,
                        size_bytes: e.size_bytes,
                        modified_ts: e.modified_ts,
                        duration_secs: None,
                        hearts: 0,
                        caption: String::new(),
                    }
                }
            })
            .collect();

        let start_idx = target_path
            .as_deref()
            .and_then(|tp| items.iter().position(|it| it.path == tp))
            .unwrap_or(0);

        if let Some(ref lb) = *self.lightbox.borrow() {
            lb.open(items, start_idx);
        }
    }

    fn apply_theme(&self, theme: ThemeMode) {
        self.theme.set(theme);
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(theme == ThemeMode::Dark);
        }
        self.window.remove_css_class("theme-light");
        self.window.remove_css_class("theme-dark");
        match theme {
            ThemeMode::Light => {
                self.window.add_css_class("theme-light");
                self.theme_btn.set_label("🌙");
            }
            ThemeMode::Dark => {
                self.window.add_css_class("theme-dark");
                self.theme_btn.set_label("☀");
            }
        }
        let _ = self.db.borrow().set_theme(theme);
    }

    fn toggle_sidebar(&self) {
        if self.sidebar.is_visible() {
            let cur = self.body_paned.position();
            if cur >= MIN_SIDEBAR_PX {
                self.last_sidebar_width.set(cur);
            }
            self.sidebar.set_visible(false);
            self.sidebar_expand_bar.set_visible(true);
        } else {
            self.sidebar_expand_bar.set_visible(false);
            self.sidebar.set_visible(true);
            let target = self.last_sidebar_width.get().max(MIN_SIDEBAR_PX);
            self.body_paned.set_position(target);
        }
    }

    fn setup_grid_factory(&self, factory: &gtk4::SignalListItemFactory) {
        let active_tiles_setup = Rc::clone(&self.active_tiles);
        factory.connect_setup(move |_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk4::ListItem>()
                .expect("GtkGridView yields ListItem");

            let card = gtk4::Overlay::new();
            card.add_css_class("thumb-card");
            card.set_size_request(THUMB_TILE_PX, THUMB_TILE_PX);
            card.set_overflow(gtk4::Overflow::Hidden);

            let picture = gtk4::Picture::new();
            picture.set_size_request(THUMB_TILE_PX, THUMB_TILE_PX);
            picture.set_content_fit(gtk4::ContentFit::Cover);
            picture.set_can_shrink(true);
            card.set_child(Some(&picture));

            let heart_badge = gtk4::Label::new(None);
            heart_badge.add_css_class("thumb-heart-badge");
            heart_badge.set_halign(gtk4::Align::End);
            heart_badge.set_valign(gtk4::Align::Start);
            heart_badge.set_visible(false);
            card.add_overlay(&heart_badge);

            let media_badge = gtk4::Label::new(None);
            media_badge.add_css_class("thumb-media-badge");
            media_badge.set_halign(gtk4::Align::Start);
            media_badge.set_valign(gtk4::Align::End);
            media_badge.set_visible(false);
            card.add_overlay(&media_badge);

            let widgets = Rc::new(TileWidgets {
                picture,
                heart_badge,
                media_badge,
                bound_item_id: Cell::new(0),
            });
            unsafe {
                card.set_data("tile_widgets", Rc::clone(&widgets));
            }
            active_tiles_setup.borrow_mut().push(widgets);
            list_item.set_child(Some(&card));
        });

        let c_bind = self.clone();
        factory.connect_bind(move |_, list_item| {
            let list_item = list_item.downcast_ref::<gtk4::ListItem>().unwrap();
            let Some(obj) = list_item.item().and_downcast::<MediaGObject>() else {
                return;
            };
            let Some(card) = list_item.child().and_downcast::<gtk4::Overlay>() else {
                return;
            };
            let Some(tw) = (unsafe { card.data::<Rc<TileWidgets>>("tile_widgets") }) else {
                return;
            };
            let tw = unsafe { tw.as_ref() };

            let item = obj.item();
            tw.bound_item_id.set(item.id);
            update_tile_badges(tw, &item);

            if let Some(tex) = c_bind.tex_cache.borrow_mut().get(&item.id).cloned() {
                tw.picture.set_paintable(Some(&tex));
                return;
            }

            let cache_path = c_bind
                .thumb_pool
                .thumb_cache_path(&item.path, item.modified_ts);
            if cache_path.exists() {
                if let Ok(tex) = gdk::Texture::from_filename(&cache_path) {
                    tw.picture.set_paintable(Some(&tex));
                    c_bind.tex_cache.borrow_mut().put(item.id, tex);
                    if item.kind == MediaKind::Video && item.duration_secs.is_none() {
                        c_bind.thumb_pool.enqueue(ThumbRequest {
                            item_id: item.id,
                            path: item.path,
                            modified_ts: item.modified_ts,
                            kind: item.kind,
                        });
                    }
                    return;
                }
            }

            tw.picture.set_paintable(gdk::Paintable::NONE);
            c_bind.thumb_pool.enqueue(ThumbRequest {
                item_id: item.id,
                path: item.path,
                modified_ts: item.modified_ts,
                kind: item.kind,
            });
        });

        factory.connect_unbind(|_, list_item| {
            let list_item = list_item.downcast_ref::<gtk4::ListItem>().unwrap();
            if let Some(card) = list_item.child().and_downcast::<gtk4::Overlay>() {
                if let Some(tw) = unsafe { card.data::<Rc<TileWidgets>>("tile_widgets") } {
                    let tw = unsafe { tw.as_ref() };
                    tw.bound_item_id.set(0);
                    tw.picture.set_paintable(gdk::Paintable::NONE);
                }
            }
        });
    }

    fn wire_events(
        &self,
        sidebar_toggle_btn: &gtk4::Button,
        add_folder_btn: &gtk4::Button,
        grid_view: &gtk4::GridView,
    ) {
        {
            let c = self.clone();
            sidebar_toggle_btn.connect_clicked(move |_| c.toggle_sidebar());
        }
        {
            let c = self.clone();
            self.sidebar_expand_bar
                .connect_clicked(move |_| c.toggle_sidebar());
        }

        {
            let c = self.clone();
            add_folder_btn.connect_clicked(move |_| c.prompt_add_folder());
        }
        {
            let c = self.clone();
            self.empty_add_btn
                .connect_clicked(move |_| c.prompt_add_folder());
        }

        // All Media resets folder + media type filter.
        {
            let c = self.clone();
            self.all_media_btn.connect_clicked(move |_| {
                c.selected_folder.set(None);
                c.media_filter.set(MediaFilter::All);
                c.refresh_folders();
                c.reload_media_from_db();
            });
        }

        // Images sub-filter under All Media (cumulative across all folders).
        {
            let c = self.clone();
            self.images_filter_btn.connect_clicked(move |_| {
                let switching_folder = c.selected_folder.get().is_some();
                let next = if !switching_folder && c.media_filter.get() == MediaFilter::Images {
                    MediaFilter::All
                } else {
                    MediaFilter::Images
                };
                c.selected_folder.set(None);
                c.media_filter.set(next);
                c.refresh_folders();
                if switching_folder {
                    c.reload_media_from_db();
                } else {
                    c.apply_filter_and_reset_page();
                }
            });
        }

        // Videos (+ GIFs) sub-filter under All Media (cumulative across all folders).
        {
            let c = self.clone();
            self.videos_filter_btn.connect_clicked(move |_| {
                let switching_folder = c.selected_folder.get().is_some();
                let next = if !switching_folder && c.media_filter.get() == MediaFilter::Videos {
                    MediaFilter::All
                } else {
                    MediaFilter::Videos
                };
                c.selected_folder.set(None);
                c.media_filter.set(next);
                c.refresh_folders();
                if switching_folder {
                    c.reload_media_from_db();
                } else {
                    c.apply_filter_and_reset_page();
                }
            });
        }

        // Manual Sync button.
        {
            let c = self.clone();
            self.sync_btn.connect_clicked(move |_| c.trigger_sync(None));
        }

        // Theme toggle.
        {
            let c = self.clone();
            self.theme_btn.connect_clicked(move |_| {
                let next = match c.theme.get() {
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::Light,
                };
                c.apply_theme(next);
            });
        }

        // Fuzzy Search entry & scope toggle.
        {
            let c = self.clone();
            self.search_entry.connect_changed(move |_| {
                c.apply_filter_and_reset_page();
            });
        }
        {
            let c = self.clone();
            self.search_scope_btn.connect_clicked(move |btn| {
                let next = match c.search_scope.get() {
                    SearchScope::All => SearchScope::Name,
                    SearchScope::Name => SearchScope::Caption,
                    SearchScope::Caption => SearchScope::All,
                };
                c.search_scope.set(next);
                btn.set_label(match next {
                    SearchScope::All => "All",
                    SearchScope::Name => "Name",
                    SearchScope::Caption => "Caption",
                });
                c.apply_filter_and_reset_page();
            });
        }

        // Sort Dropdown options.
        {
            let c = self.clone();
            self.sort_opt_date.connect_clicked(move |_| {
                c.sort_popover.popdown();
                c.base_sort_field.set(SortField::Date);
                c.set_sort(SortField::Date);
            });
        }
        {
            let c = self.clone();
            self.sort_opt_size.connect_clicked(move |_| {
                c.sort_popover.popdown();
                c.base_sort_field.set(SortField::Size);
                c.set_sort(SortField::Size);
            });
        }

        // Icon-only Heart sort toggle.
        {
            let c = self.clone();
            self.heart_sort_btn.connect_clicked(move |_| {
                if c.sort_field.get() == SortField::Hearts {
                    let prev = c.base_sort_field.get();
                    c.set_sort(prev);
                } else {
                    c.set_sort(SortField::Hearts);
                }
            });
        }

        // Sort Direction toggle.
        {
            let c = self.clone();
            self.sort_dir_btn.connect_clicked(move |btn| {
                let next = !c.sort_desc.get();
                c.sort_desc.set(next);
                btn.set_label(if next { "↓" } else { "↑" });
                c.reload_media_from_db();
            });
        }

        // Grid item click -> open Lightbox at that item.
        {
            let c = self.clone();
            grid_view.connect_activate(move |_, pos| {
                let filtered = c.filtered_indices.borrow();
                let all = c.all_items.borrow();
                let list: Vec<MediaItem> = filtered
                    .iter()
                    .filter_map(|&idx| all.get(idx).cloned())
                    .collect();
                if let Some(ref lb) = *c.lightbox.borrow() {
                    lb.open(list, pos as usize);
                }
            });
        }

        // Scroll-driven auto load more + Load More button.
        {
            let c = self.clone();
            self.load_more_btn
                .connect_clicked(move |_| c.load_more_chunk());
        }
        {
            let vadj = self.grid_scroll.vadjustment();
            let c = self.clone();
            vadj.connect_value_changed(move |adj| {
                let upper = adj.upper();
                let page = adj.page_size();
                if upper > page && (adj.value() + page) >= (upper - page * 0.6) {
                    c.load_more_chunk();
                }
            });
        }

        // Global keyboard shortcuts.
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let c = self.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if let Some(ref lb) = *c.lightbox.borrow() {
                    if lb.is_open() {
                        if lb.handle_key(key, mods) {
                            return glib::Propagation::Stop;
                        }
                        return glib::Propagation::Proceed;
                    }
                }
                if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                    match key {
                        gdk::Key::b | gdk::Key::B => {
                            c.toggle_sidebar();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::f | gdk::Key::F => {
                            c.search_entry.grab_focus();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::r | gdk::Key::R => {
                            c.trigger_sync(None);
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }
                glib::Propagation::Proceed
            });
            let c_rel = self.clone();
            key_ctrl.connect_key_released(move |_, key, _, _| {
                if let Some(ref lb) = *c_rel.lightbox.borrow() {
                    lb.handle_key_release(key);
                }
            });
            self.window.add_controller(key_ctrl);
        }

        // Background pump (70ms).
        {
            let c = self.clone();
            glib::timeout_add_local(Duration::from_millis(70), move || {
                c.poll_background_work();
                glib::ControlFlow::Continue
            });
        }
    }

    fn set_sort(&self, field: SortField) {
        self.sort_field.set(field);
        self.sort_opt_date.remove_css_class("active");
        self.sort_opt_size.remove_css_class("active");
        self.heart_sort_btn.remove_css_class("active");

        match field {
            SortField::Date => {
                self.sort_opt_date.add_css_class("active");
                self.sort_menu_btn.set_label("Sort: Date");
            }
            SortField::Size => {
                self.sort_opt_size.add_css_class("active");
                self.sort_menu_btn.set_label("Sort: Size");
            }
            SortField::Hearts => {
                self.heart_sort_btn.add_css_class("active");
                self.sort_menu_btn.set_label(match self.base_sort_field.get() {
                    SortField::Size => "Sort: Size",
                    _ => "Sort: Date",
                });
            }
        }
        self.reload_media_from_db();
    }

    fn refresh_filter_styles(&self) {
        let selected_folder = self.selected_folder.get();
        let mf = self.media_filter.get();

        if selected_folder.is_none() && mf == MediaFilter::All {
            self.all_media_btn.add_css_class("active");
        } else {
            self.all_media_btn.remove_css_class("active");
        }

        if selected_folder.is_none() && mf == MediaFilter::Images {
            self.images_filter_btn.add_css_class("active");
        } else {
            self.images_filter_btn.remove_css_class("active");
        }

        if selected_folder.is_none() && mf == MediaFilter::Videos {
            self.videos_filter_btn.add_css_class("active");
        } else {
            self.videos_filter_btn.remove_css_class("active");
        }
    }

    fn prompt_add_folder(&self) {
        let dialog = gtk4::FileDialog::builder()
            .title("Select Media Folder")
            .modal(true)
            .build();
        let c = self.clone();
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |res| {
            if let Ok(file) = res {
                if let Some(path) = file.path() {
                    if let Ok(folder_id) = c.db.borrow().add_folder(&path) {
                        c.refresh_folders();
                        c.trigger_sync(Some(folder_id));
                    }
                }
            }
        });
    }

    fn trigger_sync(&self, target_folder_id: Option<i64>) {
        if self.syncing.get() {
            return;
        }
        self.syncing.set(true);
        self.sync_btn.set_sensitive(false);
        self.sync_btn.set_label("↻ Syncing…");
        self.status_label.set_text("Scanning…");

        let db_path = Database::default_db_path();
        let result_slot = Arc::clone(&self.sync_result);
        std::thread::spawn(move || {
            let res = sync_folders_in_db(&db_path, target_folder_id);
            *result_slot.lock().unwrap() = Some(res);
        });
    }

    fn refresh_folders(&self) {
        while let Some(child) = self.folders_box.first_child() {
            self.folders_box.remove(&child);
        }

        let folders = self.db.borrow().list_folders().unwrap_or_default();
        let total: i64 = folders.iter().map(|f| f.item_count).sum();
        let total_imgs: i64 = folders.iter().map(|f| f.image_count).sum();
        let total_vids: i64 = folders.iter().map(|f| f.video_count).sum();
        self.all_count_label.set_text(&total.to_string());
        self.images_count_label.set_text(&total_imgs.to_string());
        self.videos_count_label.set_text(&total_vids.to_string());

        let selected = self.selected_folder.get();
        let cur_filter = self.media_filter.get();
        self.refresh_filter_styles();

        // Update overall Collapse/Expand All button label.
        {
            let exp_set = self.expanded_folders.borrow();
            let all_expanded = !folders.is_empty() && folders.iter().all(|f| exp_set.contains(&f.id));
            self.folders_toggle_all_btn
                .set_label(if all_expanded { "▾" } else { "▸" });
            self.folders_toggle_all_btn
                .set_tooltip_text(Some(if all_expanded {
                    "Collapse all folders"
                } else {
                    "Expand all folders"
                }));
        }

        for folder in folders {
            let folder_group = gtk4::Box::new(gtk4::Orientation::Vertical, 2);

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
            let fid = folder.id;
            let is_expanded = self.expanded_folders.borrow().contains(&fid);

            let chevron_btn = gtk4::Button::with_label(if is_expanded { "▾" } else { "▸" });
            chevron_btn.add_css_class("folder-chevron-btn");
            chevron_btn.set_tooltip_text(Some("Collapse / expand Images & Videos"));

            let btn = gtk4::Button::new();
            btn.add_css_class("folder-row");
            btn.set_hexpand(true);
            btn.set_tooltip_text(Some(&folder.path));
            let is_this_folder = selected == Some(folder.id);
            if is_this_folder && cur_filter == MediaFilter::All {
                btn.add_css_class("active");
            }

            let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            let name_lbl = gtk4::Label::new(Some(&folder.name));
            name_lbl.set_halign(gtk4::Align::Start);
            name_lbl.set_hexpand(true);
            name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let cnt_lbl = gtk4::Label::new(Some(&folder.item_count.to_string()));
            cnt_lbl.add_css_class("muted-text");

            inner.append(&name_lbl);
            inner.append(&cnt_lbl);
            btn.set_child(Some(&inner));

            let c_sel = self.clone();
            btn.connect_clicked(move |_| {
                c_sel.selected_folder.set(Some(fid));
                c_sel.media_filter.set(MediaFilter::All);
                c_sel.refresh_folders();
                c_sel.reload_media_from_db();
            });

            let rm_btn = gtk4::Button::with_label("×");
            rm_btn.add_css_class("folder-remove-btn");
            rm_btn.set_tooltip_text(Some("Remove folder from library (keeps files on disk)"));
            let c_rm = self.clone();
            rm_btn.connect_clicked(move |_| {
                let _ = c_rm.db.borrow().remove_folder(fid);
                c_rm.expanded_folders.borrow_mut().remove(&fid);
                if c_rm.selected_folder.get() == Some(fid) {
                    c_rm.selected_folder.set(None);
                    c_rm.media_filter.set(MediaFilter::All);
                }
                c_rm.refresh_folders();
                c_rm.reload_media_from_db();
            });

            row.append(&chevron_btn);
            row.append(&btn);
            row.append(&rm_btn);
            folder_group.append(&row);

            // Per-folder Images / Videos (including GIFs) sub-section.
            let sub_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            sub_box.add_css_class("sidebar-subsection");
            sub_box.set_visible(is_expanded);

            {
                let c_tog = self.clone();
                chevron_btn.connect_clicked(move |_| {
                    {
                        let mut set = c_tog.expanded_folders.borrow_mut();
                        if set.contains(&fid) {
                            set.remove(&fid);
                        } else {
                            set.insert(fid);
                        }
                    }
                    c_tog.refresh_folders();
                });
            }

            let (img_btn, img_cnt) = make_sidebar_filter_row("Images", true);
            img_cnt.set_text(&folder.image_count.to_string());
            if is_this_folder && cur_filter == MediaFilter::Images {
                img_btn.add_css_class("active");
            }
            {
                let c_img = self.clone();
                img_btn.connect_clicked(move |_| {
                    let switching = c_img.selected_folder.get() != Some(fid);
                    let next = if !switching && c_img.media_filter.get() == MediaFilter::Images {
                        MediaFilter::All
                    } else {
                        MediaFilter::Images
                    };
                    c_img.selected_folder.set(Some(fid));
                    c_img.media_filter.set(next);
                    c_img.refresh_folders();
                    if switching {
                        c_img.reload_media_from_db();
                    } else {
                        c_img.apply_filter_and_reset_page();
                    }
                });
            }

            let (vid_btn, vid_cnt) = make_sidebar_filter_row("Videos", true);
            vid_cnt.set_text(&folder.video_count.to_string());
            vid_btn.set_tooltip_text(Some("Videos and GIFs in this folder"));
            if is_this_folder && cur_filter == MediaFilter::Videos {
                vid_btn.add_css_class("active");
            }
            {
                let c_vid = self.clone();
                vid_btn.connect_clicked(move |_| {
                    let switching = c_vid.selected_folder.get() != Some(fid);
                    let next = if !switching && c_vid.media_filter.get() == MediaFilter::Videos {
                        MediaFilter::All
                    } else {
                        MediaFilter::Videos
                    };
                    c_vid.selected_folder.set(Some(fid));
                    c_vid.media_filter.set(next);
                    c_vid.refresh_folders();
                    if switching {
                        c_vid.reload_media_from_db();
                    } else {
                        c_vid.apply_filter_and_reset_page();
                    }
                });
            }

            sub_box.append(&img_btn);
            sub_box.append(&vid_btn);
            folder_group.append(&sub_box);

            self.folders_box.append(&folder_group);
        }
    }

    fn reload_media_from_db(&self) {
        let items = self
            .db
            .borrow()
            .list_media(
                self.selected_folder.get(),
                self.sort_field.get(),
                self.sort_desc.get(),
            )
            .unwrap_or_default();
        *self.all_items.borrow_mut() = items;
        self.apply_filter_and_reset_page();
    }

    fn apply_filter_and_reset_page(&self) {
        let query = self.search_entry.text().to_string();
        let mf = self.media_filter.get();
        let indices = {
            let items = self.all_items.borrow();
            let fuzzy = fuzzy_filter_indices(&items, &query, self.search_scope.get());
            if mf == MediaFilter::All {
                fuzzy
            } else {
                fuzzy
                    .into_iter()
                    .filter(|&idx| items.get(idx).is_some_and(|it| mf.matches(it.kind)))
                    .collect()
            }
        };
        let total = indices.len();
        *self.filtered_indices.borrow_mut() = indices;
        self.visible_count.set(PAGE_CHUNK.min(total));
        self.rebuild_grid_store();
    }

    fn rebuild_grid_store(&self) {
        self.grid_store.remove_all();

        let filtered = self.filtered_indices.borrow();
        let all = self.all_items.borrow();
        let total = filtered.len();

        if total == 0 {
            let has_folders = !self
                .db
                .borrow()
                .list_folders()
                .unwrap_or_default()
                .is_empty();
            if !has_folders {
                self.empty_title.set_text("No media folders yet");
                self.empty_subtitle
                    .set_text("Add one or more folders to browse photos, GIFs, and videos.");
                self.empty_add_btn.set_visible(true);
            } else if !self.search_entry.text().trim().is_empty() {
                self.empty_title.set_text("No matching media");
                self.empty_subtitle.set_text(
                    "Try another fuzzy keyword or switch search scope (All / Name / Caption).",
                );
                self.empty_add_btn.set_visible(false);
            } else if self.media_filter.get() != MediaFilter::All {
                let kind_lbl = match self.media_filter.get() {
                    MediaFilter::Images => "images",
                    MediaFilter::Videos => "videos or GIFs",
                    MediaFilter::All => "media",
                };
                self.empty_title.set_text(&format!("No {kind_lbl} here"));
                self.empty_subtitle
                    .set_text("Switch back to All Media or select another folder.");
                self.empty_add_btn.set_visible(false);
            } else {
                self.empty_title.set_text("Folder is empty");
                self.empty_subtitle
                    .set_text("Click ↻ Sync if you recently added photos, GIFs, or videos.");
                self.empty_add_btn.set_visible(false);
            }
            self.content_stack.set_visible_child_name("empty");
            self.load_more_btn.set_visible(false);
            self.status_label.set_text("0 items");
            return;
        }

        self.content_stack.set_visible_child_name("grid");
        let limit = self.visible_count.get().min(total);
        let batch: Vec<MediaGObject> = filtered[..limit]
            .iter()
            .filter_map(|&idx| all.get(idx).cloned().map(MediaGObject::new))
            .collect();
        self.grid_store.extend_from_slice(&batch);

        self.update_load_more_ui(limit, total);
    }

    fn load_more_chunk(&self) {
        let filtered = self.filtered_indices.borrow();
        let total = filtered.len();
        let cur = self.visible_count.get();
        if cur >= total {
            return;
        }
        let next = (cur + PAGE_CHUNK).min(total);
        let all = self.all_items.borrow();
        let batch: Vec<MediaGObject> = filtered[cur..next]
            .iter()
            .filter_map(|&idx| all.get(idx).cloned().map(MediaGObject::new))
            .collect();
        self.grid_store.extend_from_slice(&batch);
        self.visible_count.set(next);
        self.update_load_more_ui(next, total);
    }

    fn update_load_more_ui(&self, loaded: usize, total: usize) {
        let remaining = total.saturating_sub(loaded);
        if remaining > 0 {
            self.load_more_btn
                .set_label(&format!("Load more ({remaining} remaining)"));
            self.load_more_btn.set_visible(true);
        } else {
            self.load_more_btn.set_visible(false);
        }
        self.status_label
            .set_text(&format!("{loaded} / {total} items"));
    }

    fn on_item_hearts_updated(&self, item_id: i64, hearts: i64) {
        let _ = self.db.borrow().set_hearts(item_id, hearts);

        if let Some(it) = self
            .all_items
            .borrow_mut()
            .iter_mut()
            .find(|i| i.id == item_id)
        {
            it.hearts = hearts;
        }

        let n = self.grid_store.n_items();
        for i in 0..n {
            if let Some(obj) = self.grid_store.item(i).and_downcast::<MediaGObject>() {
                if obj.item_id() == item_id {
                    obj.update_hearts(hearts);
                    let updated = obj.item();
                    for tw in self.active_tiles.borrow().iter() {
                        if tw.bound_item_id.get() == item_id {
                            update_tile_badges(tw, &updated);
                        }
                    }
                    break;
                }
            }
        }
    }

    fn on_item_caption_updated(&self, item_id: i64, caption: String) {
        let _ = self.db.borrow().set_caption(item_id, &caption);
        if let Some(it) = self
            .all_items
            .borrow_mut()
            .iter_mut()
            .find(|i| i.id == item_id)
        {
            it.caption = caption.clone();
        }
        let n = self.grid_store.n_items();
        for i in 0..n {
            if let Some(obj) = self.grid_store.item(i).and_downcast::<MediaGObject>() {
                if obj.item_id() == item_id {
                    obj.update_caption(caption);
                    break;
                }
            }
        }
    }

    fn poll_background_work(&self) {
        let done_sync = self.sync_result.lock().unwrap().take();
        if let Some(res) = done_sync {
            self.syncing.set(false);
            self.sync_btn.set_sensitive(true);
            self.sync_btn.set_label("↻ Sync");
            match res {
                Ok(stats) => {
                    self.refresh_folders();
                    self.reload_media_from_db();
                    self.status_label
                        .set_text(&format!("Synced (+{} / -{})", stats.added, stats.removed));
                }
                Err(err) => {
                    self.status_label.set_text(&format!("Sync error: {err}"));
                }
            }
        }

        let ready = self.thumb_pool.drain_ready();
        if ready.is_empty() {
            return;
        }
        let tiles = self.active_tiles.borrow();
        for item in ready {
            if let Some(dur) = item.duration_secs {
                let _ = self.db.borrow().set_duration(item.item_id, dur);
                if let Some(it) = self
                    .all_items
                    .borrow_mut()
                    .iter_mut()
                    .find(|i| i.id == item.item_id)
                {
                    it.duration_secs = Some(dur);
                }
                let n = self.grid_store.n_items();
                for i in 0..n {
                    if let Some(obj) = self.grid_store.item(i).and_downcast::<MediaGObject>() {
                        if obj.item_id() == item.item_id {
                            obj.update_duration(dur);
                            break;
                        }
                    }
                }
            }

            if Path::new(&item.thumb_path).exists() {
                if let Ok(tex) = gdk::Texture::from_filename(&item.thumb_path) {
                    self.tex_cache.borrow_mut().put(item.item_id, tex.clone());
                    for tw in tiles.iter() {
                        if tw.bound_item_id.get() == item.item_id {
                            tw.picture.set_paintable(Some(&tex));
                            if let Some(dur) = item.duration_secs {
                                tw.media_badge.set_text(&format_duration(dur));
                                tw.media_badge.set_visible(true);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn make_sidebar_filter_row(title: &str, is_sub: bool) -> (gtk4::Button, gtk4::Label) {
    let btn = gtk4::Button::new();
    btn.add_css_class("folder-row");
    if is_sub {
        btn.add_css_class("sidebar-sub-row");
    }
    let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let lbl = gtk4::Label::new(Some(title));
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_hexpand(true);
    lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let cnt = gtk4::Label::new(Some("0"));
    cnt.add_css_class("muted-text");
    row_box.append(&lbl);
    row_box.append(&cnt);
    btn.set_child(Some(&row_box));
    (btn, cnt)
}

fn update_tile_badges(tw: &TileWidgets, item: &MediaItem) {
    if item.hearts > 0 {
        if item.hearts == 1 {
            tw.heart_badge.set_text("♥");
        } else {
            tw.heart_badge.set_text(&format!("♥ {}", item.hearts));
        }
        tw.heart_badge.set_visible(true);
    } else {
        tw.heart_badge.set_visible(false);
    }

    match item.kind {
        MediaKind::Image => tw.media_badge.set_visible(false),
        MediaKind::Gif => {
            tw.media_badge.set_text("GIF");
            tw.media_badge.set_visible(true);
        }
        MediaKind::Video => {
            if let Some(dur) = item.duration_secs {
                tw.media_badge.set_text(&format_duration(dur));
            } else {
                tw.media_badge.set_text("VIDEO");
            }
            tw.media_badge.set_visible(true);
        }
    }
}
