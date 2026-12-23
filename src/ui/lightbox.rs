use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use image::RgbaImage;

use crate::model::{format_duration, format_size, MediaItem, MediaKind};
use crate::ui::video_player::{ScaleMode, VideoPlayerWidget};

const SPEED_STEPS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
const MAX_ZOOM: f64 = 8.0;
const ZOOM_STEP_FACTOR: f64 = 1.25;
const MIN_DRAG_PX: f64 = 16.0;

pub struct LightboxCallbacks {
    pub on_hearts_changed: Rc<dyn Fn(i64, i64)>,
    pub on_caption_changed: Rc<dyn Fn(i64, String)>,
    pub on_caption_visibility_changed: Rc<dyn Fn(bool)>,
    pub on_closed: Rc<dyn Fn()>,
}

struct ImageDecodeResult {
    gen: u64,
    image: RgbaImage,
}

#[derive(Clone, Copy, Default)]
struct DragSelection {
    active: bool,
    start_x: f64,
    start_y: f64,
    cur_x: f64,
    cur_y: f64,
}

#[derive(Clone)]
pub struct LightboxView {
    root: gtk4::Box,
    window: gtk4::ApplicationWindow,
    backdrop_target: gtk4::Widget,

    // Media stage widgets
    stage_overlay: gtk4::Overlay,
    media_stack: gtk4::Stack,
    selection_canvas: gtk4::DrawingArea,
    image_fit_picture: gtk4::Picture,
    image_orig_picture: gtk4::Picture,
    video_player: VideoPlayerWidget,

    // Chrome & controls
    top_chrome_bar: gtk4::Box,
    close_btn: gtk4::Button,
    focus_btn: gtk4::Button,
    scale_mode_btn: gtk4::Button,
    meta_label: gtk4::Label,
    prev_btn: gtk4::Button,
    next_btn: gtk4::Button,

    // Transform & Zoom buttons
    rot_left_btn: gtk4::Button,
    rot_right_btn: gtk4::Button,
    flip_h_btn: gtk4::Button,
    flip_v_btn: gtk4::Button,
    zoom_out_btn: gtk4::Button,
    zoom_reset_btn: gtk4::Button,
    zoom_in_btn: gtk4::Button,

    // Video bar & seek HUD
    video_bar: gtk4::Box,
    play_pause_btn: gtk4::Button,
    time_label: gtk4::Label,
    seek_scale: gtk4::Scale,
    speed_main_btn: gtk4::Button,
    speed_revealer: gtk4::Revealer,
    speed_preset_btns: Rc<Vec<(f64, gtk4::Button)>>,
    mute_btn: gtk4::Button,
    seek_hud_left: gtk4::Label,
    seek_hud_right: gtk4::Label,

    // Heart pill (with hover collapsible decrement/reset)
    heart_main_btn: gtk4::Button,
    heart_revealer: gtk4::Revealer,

    // Caption bar (collapsible)
    caption_revealer: gtk4::Revealer,
    caption_toggle_btn: gtk4::Button,
    caption_entry: gtk4::Entry,
    caption_saved_label: gtk4::Label,

    // State
    items: Rc<RefCell<Vec<MediaItem>>>,
    current_index: Rc<Cell<usize>>,
    is_open: Rc<Cell<bool>>,
    focus_mode: Rc<Cell<bool>>,
    scale_mode: Rc<Cell<ScaleMode>>,
    caption_visible: Rc<Cell<bool>>,
    current_speed: Rc<Cell<f64>>,
    updating_slider: Rc<Cell<bool>>,
    updating_caption: Rc<Cell<bool>>,
    last_scroll_nav: Rc<Cell<Instant>>,
    last_video_poll: Rc<Cell<Instant>>,

    // Media transform & zoom/pan state (reset per item)
    rotation_deg: Rc<Cell<i32>>,
    flip_h: Rc<Cell<bool>>,
    flip_v: Rc<Cell<bool>>,
    zoom_level: Rc<Cell<f64>>,
    pan_cx: Rc<Cell<f64>>,
    pan_cy: Rc<Cell<f64>>,
    drag_sel: Rc<Cell<DragSelection>>,
    current_image_raw: Rc<RefCell<Option<RgbaImage>>>,
    current_image_transformed: Rc<RefCell<Option<RgbaImage>>>,

    image_gen: Rc<Cell<u64>>,
    pending_image: Arc<Mutex<Option<ImageDecodeResult>>>,
    callbacks: Rc<LightboxCallbacks>,
}

impl LightboxView {
    pub fn new(
        window: gtk4::ApplicationWindow,
        backdrop_target: gtk4::Widget,
        initial_caption_visible: bool,
        callbacks: LightboxCallbacks,
    ) -> Self {
        let callbacks = Rc::new(callbacks);

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("lightbox-scrim");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_visible(false);
        root.set_halign(gtk4::Align::Fill);
        root.set_valign(gtk4::Align::Fill);

        let center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        center_box.set_hexpand(true);
        center_box.set_vexpand(true);
        center_box.set_halign(gtk4::Align::Fill);
        center_box.set_valign(gtk4::Align::Fill);
        center_box.set_margin_top(20);
        center_box.set_margin_bottom(20);
        center_box.set_margin_start(40);
        center_box.set_margin_end(40);

        // Top row outside stage.
        let top_chrome_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        top_chrome_bar.set_hexpand(true);

        let meta_label = gtk4::Label::new(None);
        meta_label.add_css_class("floating-pill");
        meta_label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        meta_label.set_max_width_chars(54);
        meta_label.set_halign(gtk4::Align::Start);

        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);

        let caption_toggle_btn = gtk4::Button::with_label("Caption");
        caption_toggle_btn.add_css_class("floating-pill");
        caption_toggle_btn.set_tooltip_text(Some("Show or hide personal caption (C)"));

        let close_btn = gtk4::Button::with_label("✕");
        close_btn.add_css_class("floating-circle-btn");
        close_btn.set_tooltip_text(Some("Close and return to timeline (Esc)"));

        top_chrome_bar.append(&meta_label);
        top_chrome_bar.append(&spacer);
        top_chrome_bar.append(&caption_toggle_btn);
        top_chrome_bar.append(&close_btn);

        // Stage Overlay.
        let stage_overlay = gtk4::Overlay::new();
        stage_overlay.add_css_class("lightbox-stage");
        stage_overlay.set_overflow(gtk4::Overflow::Hidden);
        stage_overlay.set_hexpand(true);
        stage_overlay.set_vexpand(true);

        let media_stack = gtk4::Stack::new();
        media_stack.set_hexpand(true);
        media_stack.set_vexpand(true);
        media_stack.set_transition_type(gtk4::StackTransitionType::None);

        let image_fit_picture = gtk4::Picture::new();
        image_fit_picture.set_hexpand(true);
        image_fit_picture.set_vexpand(true);
        image_fit_picture.set_can_shrink(true);
        image_fit_picture.set_content_fit(gtk4::ContentFit::Contain);
        media_stack.add_named(&image_fit_picture, Some("image_fit"));

        let image_orig_picture = gtk4::Picture::new();
        image_orig_picture.set_can_shrink(false);
        image_orig_picture.set_halign(gtk4::Align::Center);
        image_orig_picture.set_valign(gtk4::Align::Center);
        let image_orig_scroll = gtk4::ScrolledWindow::new();
        image_orig_scroll.set_hexpand(true);
        image_orig_scroll.set_vexpand(true);
        image_orig_scroll.set_child(Some(&image_orig_picture));
        media_stack.add_named(&image_orig_scroll, Some("image_orig"));

        let video_player = VideoPlayerWidget::new();
        media_stack.add_named(video_player.widget(), Some("video"));

        stage_overlay.set_child(Some(&media_stack));

        // Transparent marquee selection canvas for left-click-drag zoom-to-region.
        let selection_canvas = gtk4::DrawingArea::new();
        selection_canvas.set_hexpand(true);
        selection_canvas.set_vexpand(true);
        selection_canvas.set_can_target(false);
        stage_overlay.add_overlay(&selection_canvas);

        // Top-left inside stage: Transform pill (Rotate/Flip) + Zoom pill (- 100% +).
        let stage_top_left = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        stage_top_left.set_halign(gtk4::Align::Start);
        stage_top_left.set_valign(gtk4::Align::Start);
        stage_top_left.set_margin_top(12);
        stage_top_left.set_margin_start(12);

        let transform_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        transform_box.add_css_class("transform-pill-box");

        let rot_left_btn = gtk4::Button::with_label("↺");
        rot_left_btn.add_css_class("transform-btn");
        rot_left_btn.set_tooltip_text(Some("Rotate Left 90° (Shift+R)"));

        let rot_right_btn = gtk4::Button::with_label("↻");
        rot_right_btn.add_css_class("transform-btn");
        rot_right_btn.set_tooltip_text(Some("Rotate Right 90° (R)"));

        let flip_h_btn = gtk4::Button::with_label("⇄");
        flip_h_btn.add_css_class("transform-btn");
        flip_h_btn.set_tooltip_text(Some("Flip Horizontal"));

        let flip_v_btn = gtk4::Button::with_label("⇅");
        flip_v_btn.add_css_class("transform-btn");
        flip_v_btn.set_tooltip_text(Some("Flip Vertical"));

        transform_box.append(&rot_left_btn);
        transform_box.append(&rot_right_btn);
        transform_box.append(&flip_h_btn);
        transform_box.append(&flip_v_btn);

        let zoom_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        zoom_box.add_css_class("transform-pill-box");

        let zoom_out_btn = gtk4::Button::with_label("−");
        zoom_out_btn.add_css_class("transform-btn");
        zoom_out_btn.set_tooltip_text(Some("Zoom Out (-)"));

        let zoom_reset_btn = gtk4::Button::with_label("100%");
        zoom_reset_btn.add_css_class("zoom-pct-btn");
        zoom_reset_btn.set_width_request(48);
        zoom_reset_btn.set_tooltip_text(Some(
            "Reset zoom (0) — Or left-click & drag anywhere on media to zoom into an area",
        ));

        let zoom_in_btn = gtk4::Button::with_label("+");
        zoom_in_btn.add_css_class("transform-btn");
        zoom_in_btn.set_tooltip_text(Some("Zoom In (+)"));

        zoom_box.append(&zoom_out_btn);
        zoom_box.append(&zoom_reset_btn);
        zoom_box.append(&zoom_in_btn);

        stage_top_left.append(&transform_box);
        stage_top_left.append(&zoom_box);
        stage_overlay.add_overlay(&stage_top_left);

        // Top-right inside stage: Scale mode pill (Focus Mode) + Focus Mode button.
        let stage_top_right = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        stage_top_right.set_halign(gtk4::Align::End);
        stage_top_right.set_valign(gtk4::Align::Start);
        stage_top_right.set_margin_top(12);
        stage_top_right.set_margin_end(12);

        let scale_mode_btn = gtk4::Button::with_label("Fit");
        scale_mode_btn.add_css_class("floating-pill");
        scale_mode_btn.set_tooltip_text(Some("Toggle Fit / Fill Page / Original 1:1 Resolution"));
        scale_mode_btn.set_visible(false);

        let focus_btn = gtk4::Button::with_label("⛶");
        focus_btn.add_css_class("floating-circle-btn");
        focus_btn.set_tooltip_text(Some("Focus Mode — Fullscreen (F)"));

        stage_top_right.append(&scale_mode_btn);
        stage_top_right.append(&focus_btn);
        stage_overlay.add_overlay(&stage_top_right);

        // Prev / Next circular buttons.
        let prev_btn = gtk4::Button::with_label("‹");
        prev_btn.add_css_class("floating-circle-btn");
        prev_btn.set_halign(gtk4::Align::Start);
        prev_btn.set_valign(gtk4::Align::Center);
        prev_btn.set_margin_start(14);
        prev_btn.set_tooltip_text(Some("Previous (Scroll Up / Left Arrow)"));
        stage_overlay.add_overlay(&prev_btn);

        let next_btn = gtk4::Button::with_label("›");
        next_btn.add_css_class("floating-circle-btn");
        next_btn.set_halign(gtk4::Align::End);
        next_btn.set_valign(gtk4::Align::Center);
        next_btn.set_margin_end(14);
        next_btn.set_tooltip_text(Some("Next (Scroll Down / Right Arrow)"));
        stage_overlay.add_overlay(&next_btn);

        // Seek HUD badges.
        let seek_hud_left = gtk4::Label::new(Some("« 10s"));
        seek_hud_left.add_css_class("seek-hud-badge");
        seek_hud_left.set_halign(gtk4::Align::Start);
        seek_hud_left.set_valign(gtk4::Align::Center);
        seek_hud_left.set_margin_start(76);
        seek_hud_left.set_visible(false);
        seek_hud_left.set_can_target(false);
        stage_overlay.add_overlay(&seek_hud_left);

        let seek_hud_right = gtk4::Label::new(Some("10s »"));
        seek_hud_right.add_css_class("seek-hud-badge");
        seek_hud_right.set_halign(gtk4::Align::End);
        seek_hud_right.set_valign(gtk4::Align::Center);
        seek_hud_right.set_margin_end(76);
        seek_hud_right.set_visible(false);
        seek_hud_right.set_can_target(false);
        stage_overlay.add_overlay(&seek_hud_right);

        // Bottom-center Video Control Bar (with auto-collapsible hover playback speed!).
        let video_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        video_bar.add_css_class("video-controls-bar");
        video_bar.set_halign(gtk4::Align::Center);
        video_bar.set_valign(gtk4::Align::End);
        video_bar.set_visible(false);

        let play_pause_btn = gtk4::Button::with_label("⏸");
        play_pause_btn.add_css_class("video-ctrl-btn");
        play_pause_btn.set_tooltip_text(Some("Play / Pause (Space)"));

        let time_label = gtk4::Label::new(Some("0:00 / 0:00"));
        time_label.add_css_class("video-time-label");

        let seek_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 0.5);
        seek_scale.set_draw_value(false);
        seek_scale.set_hexpand(true);
        seek_scale.set_width_request(210);

        // Hover-expandable Playback Speed box (mirrors the Heart hover UX).
        let speed_hover_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        speed_hover_box.add_css_class("speed-hover-box");

        let speed_revealer = gtk4::Revealer::new();
        speed_revealer.set_transition_type(gtk4::RevealerTransitionType::SlideLeft);
        speed_revealer.set_transition_duration(140);
        speed_revealer.set_reveal_child(false);

        let speed_presets_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let mut speed_preset_btns = Vec::new();
        for &sp in &SPEED_STEPS {
            let lbl = format_speed(sp);
            let b = gtk4::Button::with_label(&lbl);
            b.add_css_class("speed-preset-btn");
            if (sp - 1.0).abs() < 0.01 {
                b.add_css_class("active");
            }
            speed_presets_row.append(&b);
            speed_preset_btns.push((sp, b));
        }
        speed_revealer.set_child(Some(&speed_presets_row));

        let speed_main_btn = gtk4::Button::with_label("1×");
        speed_main_btn.add_css_class("video-ctrl-btn");
        speed_main_btn.set_width_request(46);
        speed_main_btn.set_tooltip_text(Some("Hover to pick playback speed directly"));

        speed_hover_box.append(&speed_revealer);
        speed_hover_box.append(&speed_main_btn);

        let mute_btn = gtk4::Button::with_label("🔊");
        mute_btn.add_css_class("video-ctrl-btn");
        mute_btn.set_tooltip_text(Some("Mute / Unmute"));

        video_bar.append(&play_pause_btn);
        video_bar.append(&time_label);
        video_bar.append(&seek_scale);
        video_bar.append(&speed_hover_box);
        video_bar.append(&mute_btn);
        stage_overlay.add_overlay(&video_bar);

        // Bottom-right Heart Pill with Collapsible Hover Unlike / Reset.
        let heart_pill_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        heart_pill_box.add_css_class("heart-pill-box");
        heart_pill_box.set_halign(gtk4::Align::End);
        heart_pill_box.set_valign(gtk4::Align::End);
        heart_pill_box.set_margin_bottom(14);
        heart_pill_box.set_margin_end(14);

        let heart_revealer = gtk4::Revealer::new();
        heart_revealer.set_transition_type(gtk4::RevealerTransitionType::SlideLeft);
        heart_revealer.set_transition_duration(140);
        heart_revealer.set_reveal_child(false);

        let heart_sub_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let heart_reset_btn = gtk4::Button::with_label("↺");
        heart_reset_btn.add_css_class("heart-sub-btn");
        heart_reset_btn.set_tooltip_text(Some("Reset hearts to 0"));

        let heart_minus_btn = gtk4::Button::with_label("−");
        heart_minus_btn.add_css_class("heart-sub-btn");
        heart_minus_btn.set_tooltip_text(Some("Remove 1 heart"));

        heart_sub_box.append(&heart_reset_btn);
        heart_sub_box.append(&heart_minus_btn);
        heart_revealer.set_child(Some(&heart_sub_box));

        let heart_main_btn = gtk4::Button::with_label("♡");
        heart_main_btn.add_css_class("heart-main-btn");
        heart_main_btn.set_tooltip_text(Some("Add heart (+1) — Hover to reduce or reset"));

        heart_pill_box.append(&heart_revealer);
        heart_pill_box.append(&heart_main_btn);
        stage_overlay.add_overlay(&heart_pill_box);

        // Caption Bar below stage (collapsible).
        let caption_revealer = gtk4::Revealer::new();
        caption_revealer.set_transition_type(gtk4::RevealerTransitionType::SlideUp);
        caption_revealer.set_transition_duration(140);
        caption_revealer.set_reveal_child(initial_caption_visible);

        let caption_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        caption_bar.add_css_class("caption-bar");
        caption_bar.set_hexpand(true);

        let caption_icon = gtk4::Label::new(Some("✎"));
        caption_icon.add_css_class("muted-text");

        let caption_entry = gtk4::Entry::new();
        caption_entry.add_css_class("caption-entry");
        caption_entry.set_hexpand(true);
        caption_entry.set_placeholder_text(Some("Write your thoughts about this media..."));

        let caption_saved_label = gtk4::Label::new(Some(""));
        caption_saved_label.add_css_class("muted-text");

        caption_bar.append(&caption_icon);
        caption_bar.append(&caption_entry);
        caption_bar.append(&caption_saved_label);
        caption_revealer.set_child(Some(&caption_bar));

        center_box.append(&top_chrome_bar);
        center_box.append(&stage_overlay);
        center_box.append(&caption_revealer);
        root.append(&center_box);

        let drag_sel = Rc::new(Cell::new(DragSelection::default()));

        // Draw marquee rectangle when user drags to zoom into a specific region.
        {
            let drag_draw = Rc::clone(&drag_sel);
            selection_canvas.set_draw_func(move |_area, cr, _w, _h| {
                let sel = drag_draw.get();
                if !sel.active {
                    return;
                }
                let x = sel.start_x.min(sel.cur_x);
                let y = sel.start_y.min(sel.cur_y);
                let rw = (sel.cur_x - sel.start_x).abs();
                let rh = (sel.cur_y - sel.start_y).abs();
                if rw < 4.0 || rh < 4.0 {
                    return;
                }

                // Soft translucent highlight fill inside selected area.
                cr.set_source_rgba(0.23, 0.51, 0.96, 0.16);
                cr.rectangle(x, y, rw, rh);
                let _ = cr.fill();

                // Crisp outer dark shadow + bright white border so it pops over light or dark media.
                cr.set_line_width(3.0);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.55);
                cr.rectangle(x, y, rw, rh);
                let _ = cr.stroke();

                cr.set_line_width(1.5);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                cr.set_dash(&[6.0, 4.0], 0.0);
                cr.rectangle(x, y, rw, rh);
                let _ = cr.stroke();
            });
        }

        let view = Self {
            root,
            window,
            backdrop_target,
            stage_overlay,
            media_stack,
            selection_canvas,
            image_fit_picture,
            image_orig_picture,
            video_player,
            top_chrome_bar,
            close_btn,
            focus_btn,
            scale_mode_btn,
            meta_label,
            prev_btn,
            next_btn,
            rot_left_btn,
            rot_right_btn,
            flip_h_btn,
            flip_v_btn,
            zoom_out_btn,
            zoom_reset_btn,
            zoom_in_btn,
            video_bar,
            play_pause_btn,
            time_label,
            seek_scale,
            speed_main_btn,
            speed_revealer,
            speed_preset_btns: Rc::new(speed_preset_btns),
            mute_btn,
            seek_hud_left,
            seek_hud_right,
            heart_main_btn,
            heart_revealer,
            caption_revealer,
            caption_toggle_btn,
            caption_entry,
            caption_saved_label,
            items: Rc::new(RefCell::new(Vec::new())),
            current_index: Rc::new(Cell::new(0)),
            is_open: Rc::new(Cell::new(false)),
            focus_mode: Rc::new(Cell::new(false)),
            scale_mode: Rc::new(Cell::new(ScaleMode::Fit)),
            caption_visible: Rc::new(Cell::new(initial_caption_visible)),
            current_speed: Rc::new(Cell::new(1.0)),
            updating_slider: Rc::new(Cell::new(false)),
            updating_caption: Rc::new(Cell::new(false)),
            last_scroll_nav: Rc::new(Cell::new(Instant::now() - Duration::from_secs(1))),
            last_video_poll: Rc::new(Cell::new(Instant::now() - Duration::from_secs(1))),
            rotation_deg: Rc::new(Cell::new(0)),
            flip_h: Rc::new(Cell::new(false)),
            flip_v: Rc::new(Cell::new(false)),
            zoom_level: Rc::new(Cell::new(1.0)),
            pan_cx: Rc::new(Cell::new(0.5)),
            pan_cy: Rc::new(Cell::new(0.5)),
            drag_sel,
            current_image_raw: Rc::new(RefCell::new(None)),
            current_image_transformed: Rc::new(RefCell::new(None)),
            image_gen: Rc::new(Cell::new(0)),
            pending_image: Arc::new(Mutex::new(None)),
            callbacks,
        };

        view.wire_events(
            &speed_hover_box,
            &heart_pill_box,
            &heart_minus_btn,
            &heart_reset_btn,
        );
        view
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub fn open(&self, items: Vec<MediaItem>, index: usize) {
        if items.is_empty() {
            return;
        }
        let idx = index.min(items.len() - 1);
        *self.items.borrow_mut() = items;
        self.current_index.set(idx);
        self.is_open.set(true);
        self.root.set_visible(true);
        self.show_current();
    }

    pub fn close(&self) {
        if !self.is_open.get() {
            return;
        }
        self.flush_caption();
        if self.focus_mode.get() {
            self.set_focus_mode(false);
        }
        self.video_player.stop();
        self.current_image_raw.borrow_mut().take();
        self.current_image_transformed.borrow_mut().take();
        self.image_fit_picture.set_paintable(gdk::Paintable::NONE);
        self.image_orig_picture.set_paintable(gdk::Paintable::NONE);
        self.is_open.set(false);
        self.root.set_visible(false);
        self.backdrop_target.remove_css_class("blurred-backdrop");
        (self.callbacks.on_closed)();
    }

    pub fn next(&self) {
        let len = self.items.borrow().len();
        if len <= 1 {
            return;
        }
        self.flush_caption();
        let next_idx = (self.current_index.get() + 1) % len;
        self.current_index.set(next_idx);
        self.show_current();
    }

    pub fn prev(&self) {
        let len = self.items.borrow().len();
        if len <= 1 {
            return;
        }
        self.flush_caption();
        let cur = self.current_index.get();
        let prev_idx = if cur == 0 { len - 1 } else { cur - 1 };
        self.current_index.set(prev_idx);
        self.show_current();
    }

    pub fn toggle_focus_mode(&self) {
        self.set_focus_mode(!self.focus_mode.get());
    }

    pub fn toggle_caption(&self) {
        let next = !self.caption_visible.get();
        self.caption_visible.set(next);
        if !self.focus_mode.get() {
            self.caption_revealer.set_reveal_child(next);
        }
        (self.callbacks.on_caption_visibility_changed)(next);
    }

    pub fn add_heart(&self) {
        self.adjust_hearts(1, false);
    }

    fn is_typing_in_caption(&self) -> bool {
        if self.caption_entry.has_focus() || self.caption_entry.is_focus() {
            return true;
        }
        if let Some(focused) = gtk4::prelude::RootExt::focus(&self.window) {
            if focused == self.caption_entry || focused.is_ancestor(&self.caption_entry) {
                return true;
            }
        }
        false
    }

    pub fn handle_key(&self, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        if !self.is_open.get() {
            return false;
        }
        if self.is_typing_in_caption() {
            if key == gdk::Key::Escape {
                self.close_btn.grab_focus();
                return true;
            }
            return false;
        }

        match key {
            gdk::Key::Escape => {
                if self.focus_mode.get() {
                    self.set_focus_mode(false);
                } else {
                    self.close();
                }
                true
            }
            gdk::Key::Right => {
                self.next();
                true
            }
            gdk::Key::Left => {
                self.prev();
                true
            }
            gdk::Key::space => {
                if self.current_kind() == Some(MediaKind::Video) {
                    let paused = self.video_player.toggle_pause();
                    self.play_pause_btn
                        .set_label(if paused { "▶" } else { "⏸" });
                    return true;
                }
                false
            }
            gdk::Key::f | gdk::Key::F => {
                self.toggle_focus_mode();
                true
            }
            gdk::Key::c | gdk::Key::C => {
                self.toggle_caption();
                true
            }
            gdk::Key::h | gdk::Key::H => {
                self.add_heart();
                true
            }
            gdk::Key::r | gdk::Key::R => {
                if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                    self.rotate_by(-90);
                } else {
                    self.rotate_by(90);
                }
                true
            }
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => {
                self.zoom_by(ZOOM_STEP_FACTOR);
                true
            }
            gdk::Key::minus | gdk::Key::KP_Subtract => {
                self.zoom_by(1.0 / ZOOM_STEP_FACTOR);
                true
            }
            gdk::Key::_0 | gdk::Key::KP_0 => {
                self.reset_zoom();
                true
            }
            _ => false,
        }
    }

    fn current_kind(&self) -> Option<MediaKind> {
        let items = self.items.borrow();
        items.get(self.current_index.get()).map(|i| i.kind)
    }

    fn reset_transforms_and_zoom(&self) {
        self.rotation_deg.set(0);
        self.flip_h.set(false);
        self.flip_v.set(false);
        self.flip_h_btn.remove_css_class("active");
        self.flip_v_btn.remove_css_class("active");
        self.zoom_level.set(1.0);
        self.pan_cx.set(0.5);
        self.pan_cy.set(0.5);
        self.drag_sel.set(DragSelection::default());
        self.selection_canvas.queue_draw();
        self.update_zoom_label();
    }

    fn update_zoom_label(&self) {
        let pct = (self.zoom_level.get() * 100.0).round() as i32;
        self.zoom_reset_btn.set_label(&format!("{pct}%"));
    }

    fn zoom_by(&self, factor: f64) {
        let next = (self.zoom_level.get() * factor).clamp(1.0, MAX_ZOOM);
        let (cx, cy) = if next <= 1.01 {
            (0.5, 0.5)
        } else {
            (self.pan_cx.get(), self.pan_cy.get())
        };
        self.set_zoom_pan(next, cx, cy);
    }

    fn reset_zoom(&self) {
        self.set_zoom_pan(1.0, 0.5, 0.5);
    }

    fn set_zoom_pan(&self, zoom: f64, cx: f64, cy: f64) {
        let z = zoom.clamp(1.0, MAX_ZOOM);
        let (clamped_cx, clamped_cy) = if z <= 1.01 {
            (0.5, 0.5)
        } else {
            let half = 0.5 / z;
            (cx.clamp(half, 1.0 - half), cy.clamp(half, 1.0 - half))
        };
        self.zoom_level.set(z);
        self.pan_cx.set(clamped_cx);
        self.pan_cy.set(clamped_cy);
        self.update_zoom_label();
        self.render_zoomed_media();
    }

    /// Maps a user-drawn drag rectangle in stage widget coordinates into normalized media
    /// coordinates (accounting for current zoom/pan and aspect-ratio letterboxing) and zooms there.
    fn zoom_to_stage_rect(&self, x1: f64, y1: f64, x2: f64, y2: f64) {
        let stage_w = self.media_stack.width() as f64;
        let stage_h = self.media_stack.height() as f64;
        if stage_w <= 1.0 || stage_h <= 1.0 {
            return;
        }

        let rx = x1.min(x2).clamp(0.0, stage_w);
        let ry = y1.min(y2).clamp(0.0, stage_h);
        let rx2 = x1.max(x2).clamp(0.0, stage_w);
        let ry2 = y1.max(y2).clamp(0.0, stage_h);
        let rw = rx2 - rx;
        let rh = ry2 - ry;
        if rw < MIN_DRAG_PX || rh < MIN_DRAG_PX {
            return;
        }

        let cur_z = self.zoom_level.get();
        let cur_cx = self.pan_cx.get();
        let cur_cy = self.pan_cy.get();

        // Compute the visible content box inside the stage (handles letterboxed images accurately).
        let (disp_x, disp_y, disp_w, disp_h) = match self.current_kind() {
            Some(MediaKind::Image) => {
                if let Some(ref img) = *self.current_image_transformed.borrow() {
                    let (iw, ih) = img.dimensions();
                    let img_aspect = (iw as f64) / (ih.max(1) as f64);
                    let stage_aspect = stage_w / stage_h;
                    if img_aspect > stage_aspect {
                        let dh = stage_w / img_aspect;
                        (0.0, (stage_h - dh) * 0.5, stage_w, dh)
                    } else {
                        let dw = stage_h * img_aspect;
                        ((stage_w - dw) * 0.5, 0.0, dw, stage_h)
                    }
                } else {
                    (0.0, 0.0, stage_w, stage_h)
                }
            }
            _ => (0.0, 0.0, stage_w, stage_h),
        };

        // Normalized center of drawn box within the currently visible media slice [0..1].
        let sel_cx_vis = (((rx + rw * 0.5) - disp_x) / disp_w).clamp(0.0, 1.0);
        let sel_cy_vis = (((ry + rh * 0.5) - disp_y) / disp_h).clamp(0.0, 1.0);

        // Compose with current visible window [cur_cx - 0.5/cur_z .. cur_cx + 0.5/cur_z].
        let vis_span = 1.0 / cur_z;
        let new_cx = (cur_cx - vis_span * 0.5) + sel_cx_vis * vis_span;
        let new_cy = (cur_cy - vis_span * 0.5) + sel_cy_vis * vis_span;

        let zoom_mult = (disp_w / rw).min(disp_h / rh).max(1.1);
        let new_z = (cur_z * zoom_mult).clamp(1.0, MAX_ZOOM);

        // Ensure image is on Fit view when region-zooming.
        if self.current_kind() == Some(MediaKind::Image)
            && self.scale_mode.get() == ScaleMode::Original
        {
            self.set_scale_mode(ScaleMode::Fit);
        }

        self.set_zoom_pan(new_z, new_cx, new_cy);
    }

    fn rotate_by(&self, delta_deg: i32) {
        let next = (self.rotation_deg.get() + delta_deg).rem_euclid(360);
        self.rotation_deg.set(next);
        self.apply_current_transform();
    }

    fn toggle_flip_h(&self) {
        let next = !self.flip_h.get();
        self.flip_h.set(next);
        if next {
            self.flip_h_btn.add_css_class("active");
        } else {
            self.flip_h_btn.remove_css_class("active");
        }
        self.apply_current_transform();
    }

    fn toggle_flip_v(&self) {
        let next = !self.flip_v.get();
        self.flip_v.set(next);
        if next {
            self.flip_v_btn.add_css_class("active");
        } else {
            self.flip_v_btn.remove_css_class("active");
        }
        self.apply_current_transform();
    }

    fn apply_current_transform(&self) {
        let rot = self.rotation_deg.get();
        let fh = self.flip_h.get();
        let fv = self.flip_v.get();

        match self.current_kind() {
            Some(MediaKind::Video) | Some(MediaKind::Gif) => {
                self.video_player.set_transform(rot, fh, fv);
                self.render_zoomed_media();
            }
            Some(MediaKind::Image) => {
                let transformed = {
                    let raw_ref = self.current_image_raw.borrow();
                    raw_ref
                        .as_ref()
                        .map(|raw| transform_rgba_image(raw, rot, fh, fv))
                };
                *self.current_image_transformed.borrow_mut() = transformed;
                self.render_zoomed_media();
            }
            None => {}
        }
    }

    fn render_zoomed_media(&self) {
        let z = self.zoom_level.get();
        let cx = self.pan_cx.get();
        let cy = self.pan_cy.get();

        match self.current_kind() {
            Some(MediaKind::Video) | Some(MediaKind::Gif) => {
                self.video_player.set_zoom_pan(z, cx, cy);
            }
            Some(MediaKind::Image) => {
                let img_ref = self.current_image_transformed.borrow();
                let Some(ref full) = *img_ref else {
                    return;
                };
                if z <= 1.01 {
                    self.present_rgba_image(full, true);
                } else {
                    let (w, h) = full.dimensions();
                    let crop_w = ((w as f64) / z).round().clamp(16.0, w as f64) as u32;
                    let crop_h = ((h as f64) / z).round().clamp(16.0, h as f64) as u32;
                    let x0 = ((cx * (w as f64)) - (crop_w as f64) * 0.5)
                        .round()
                        .clamp(0.0, (w - crop_w) as f64) as u32;
                    let y0 = ((cy * (h as f64)) - (crop_h as f64) * 0.5)
                        .round()
                        .clamp(0.0, (h - crop_h) as f64) as u32;
                    let cropped = image::imageops::crop_imm(full, x0, y0, crop_w, crop_h).to_image();
                    self.present_rgba_image(&cropped, false);
                }
            }
            None => {}
        }
    }

    fn present_rgba_image(&self, img: &RgbaImage, update_orig: bool) {
        let (w, h) = img.dimensions();
        let bytes = glib::Bytes::from(img.as_raw());
        let tex = gdk::MemoryTexture::new(
            w as i32,
            h as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            (w as usize) * 4,
        );
        self.image_fit_picture.set_paintable(Some(&tex));
        if update_orig {
            self.image_orig_picture.set_paintable(Some(&tex));
            self.image_orig_picture.set_size_request(w as i32, h as i32);
        }
    }

    fn apply_speed(&self, sp: f64) {
        self.current_speed.set(sp);
        self.video_player.set_speed(sp);
        self.speed_main_btn.set_label(&format_speed(sp));
        for (val, btn) in self.speed_preset_btns.iter() {
            if (*val - sp).abs() < 0.01 {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        }
    }

    fn update_backdrop_blur(&self, is_image: bool) {
        if is_image && !self.focus_mode.get() {
            self.backdrop_target.add_css_class("blurred-backdrop");
        } else {
            self.backdrop_target.remove_css_class("blurred-backdrop");
        }
    }

    fn set_focus_mode(&self, enabled: bool) {
        self.focus_mode.set(enabled);
        let is_image = self.current_kind() == Some(MediaKind::Image);
        self.update_backdrop_blur(is_image);

        if enabled {
            self.window.fullscreen();
            self.top_chrome_bar.set_visible(false);
            self.caption_revealer.set_reveal_child(false);
            self.stage_overlay.add_css_class("focus-fullscreen");
            self.scale_mode_btn.set_visible(true);
            self.focus_btn.set_label("✕");
            self.focus_btn
                .set_tooltip_text(Some("Exit Focus Mode (Esc / F)"));
            if let Some(parent) = self.stage_overlay.parent().and_downcast::<gtk4::Box>() {
                parent.set_margin_top(0);
                parent.set_margin_bottom(0);
                parent.set_margin_start(0);
                parent.set_margin_end(0);
            }
        } else {
            self.window.unfullscreen();
            self.top_chrome_bar.set_visible(true);
            self.caption_revealer
                .set_reveal_child(self.caption_visible.get());
            self.stage_overlay.remove_css_class("focus-fullscreen");
            self.scale_mode_btn.set_visible(false);
            self.focus_btn.set_label("⛶");
            self.focus_btn
                .set_tooltip_text(Some("Focus Mode — Fullscreen (F)"));
            self.set_scale_mode(ScaleMode::Fit);
            if let Some(parent) = self.stage_overlay.parent().and_downcast::<gtk4::Box>() {
                parent.set_margin_top(20);
                parent.set_margin_bottom(20);
                parent.set_margin_start(40);
                parent.set_margin_end(40);
            }
        }
    }

    fn cycle_scale_mode(&self) {
        let next = match self.scale_mode.get() {
            ScaleMode::Fit => ScaleMode::Fill,
            ScaleMode::Fill => ScaleMode::Original,
            ScaleMode::Original => ScaleMode::Fit,
        };
        self.set_scale_mode(next);
    }

    fn set_scale_mode(&self, mode: ScaleMode) {
        self.scale_mode.set(mode);
        let label = match mode {
            ScaleMode::Fit => "Fit",
            ScaleMode::Fill => "Fill Page",
            ScaleMode::Original => "Original 1:1",
        };
        self.scale_mode_btn.set_label(label);
        self.video_player.set_scale_mode(mode);

        if self.current_kind() == Some(MediaKind::Image) {
            match mode {
                ScaleMode::Fit => {
                    self.image_fit_picture
                        .set_content_fit(gtk4::ContentFit::Contain);
                    self.media_stack.set_visible_child_name("image_fit");
                }
                ScaleMode::Fill => {
                    self.image_fit_picture
                        .set_content_fit(gtk4::ContentFit::Cover);
                    self.media_stack.set_visible_child_name("image_fit");
                }
                ScaleMode::Original => {
                    self.media_stack.set_visible_child_name("image_orig");
                }
            }
        }
    }

    fn show_current(&self) {
        let item = {
            let items = self.items.borrow();
            let Some(it) = items.get(self.current_index.get()) else {
                return;
            };
            it.clone()
        };

        self.reset_transforms_and_zoom();
        let total = self.items.borrow().len();
        let pos = self.current_index.get() + 1;
        self.meta_label.set_text(&format!(
            "{}  •  {}  ({pos}/{total})",
            item.file_name,
            format_size(item.size_bytes)
        ));

        self.prev_btn.set_visible(total > 1);
        self.next_btn.set_visible(total > 1);

        self.refresh_heart_ui(item.hearts);

        self.updating_caption.set(true);
        self.caption_entry.set_text(&item.caption);
        self.caption_saved_label.set_text("");
        self.updating_caption.set(false);

        self.update_backdrop_blur(item.kind == MediaKind::Image);

        match item.kind {
            MediaKind::Image => {
                self.video_player.stop();
                self.video_bar.set_visible(false);
                match self.scale_mode.get() {
                    ScaleMode::Original => self.media_stack.set_visible_child_name("image_orig"),
                    ScaleMode::Fill => {
                        self.image_fit_picture
                            .set_content_fit(gtk4::ContentFit::Cover);
                        self.media_stack.set_visible_child_name("image_fit");
                    }
                    ScaleMode::Fit => {
                        self.image_fit_picture
                            .set_content_fit(gtk4::ContentFit::Contain);
                        self.media_stack.set_visible_child_name("image_fit");
                    }
                }
                self.load_image_async(&item.path);
            }
            MediaKind::Gif => {
                self.current_image_raw.borrow_mut().take();
                self.current_image_transformed.borrow_mut().take();
                self.image_fit_picture.set_paintable(gdk::Paintable::NONE);
                self.image_orig_picture.set_paintable(gdk::Paintable::NONE);
                self.video_bar.set_visible(false);
                self.media_stack.set_visible_child_name("video");
                self.video_player.set_scale_mode(self.scale_mode.get());
                self.video_player.load_gif(&item.path);
            }
            MediaKind::Video => {
                self.current_image_raw.borrow_mut().take();
                self.current_image_transformed.borrow_mut().take();
                self.image_fit_picture.set_paintable(gdk::Paintable::NONE);
                self.image_orig_picture.set_paintable(gdk::Paintable::NONE);
                self.video_bar.set_visible(true);
                self.speed_revealer.set_reveal_child(false);
                self.apply_speed(1.0);
                self.play_pause_btn.set_label("⏸");
                self.mute_btn.set_label("🔊");
                self.time_label.set_text("0:00 / 0:00");
                self.updating_slider.set(true);
                self.seek_scale.set_value(0.0);
                self.updating_slider.set(false);

                self.media_stack.set_visible_child_name("video");
                self.video_player.set_scale_mode(self.scale_mode.get());
                self.video_player.load_video(&item.path);
            }
        }
    }

    fn load_image_async(&self, path: &str) {
        let gen = self.image_gen.get().wrapping_add(1);
        self.image_gen.set(gen);

        let path_owned = path.to_string();
        let slot = Arc::clone(&self.pending_image);
        std::thread::spawn(move || {
            let Ok(reader) = image::ImageReader::open(Path::new(&path_owned)) else {
                return;
            };
            let Ok(reader) = reader.with_guessed_format() else {
                return;
            };
            let Ok(img) = reader.decode() else {
                return;
            };
            let img = if img.width() > 4096 || img.height() > 4096 {
                img.resize(4096, 4096, image::imageops::FilterType::Triangle)
            } else {
                img
            };
            let rgba = img.to_rgba8();
            let mut guard = slot.lock().unwrap();
            *guard = Some(ImageDecodeResult { gen, image: rgba });
        });
    }

    fn refresh_heart_ui(&self, hearts: i64) {
        if hearts > 0 {
            self.heart_main_btn.set_label(&format!("♥ {hearts}"));
            self.heart_main_btn.add_css_class("liked");
        } else {
            self.heart_main_btn.set_label("♡");
            self.heart_main_btn.remove_css_class("liked");
            self.heart_revealer.set_reveal_child(false);
        }
    }

    fn adjust_hearts(&self, delta: i64, reset: bool) {
        let (item_id, new_hearts) = {
            let mut items = self.items.borrow_mut();
            let Some(item) = items.get_mut(self.current_index.get()) else {
                return;
            };
            item.hearts = if reset {
                0
            } else {
                (item.hearts + delta).max(0)
            };
            (item.id, item.hearts)
        };
        self.refresh_heart_ui(new_hearts);
        (self.callbacks.on_hearts_changed)(item_id, new_hearts);
    }

    fn flush_caption(&self) {
        if self.updating_caption.get() {
            return;
        }
        let text = self.caption_entry.text().to_string();
        let changed = {
            let mut items = self.items.borrow_mut();
            let Some(item) = items.get_mut(self.current_index.get()) else {
                return;
            };
            if item.caption == text {
                None
            } else {
                item.caption = text.clone();
                Some(item.id)
            }
        };
        if let Some(id) = changed {
            (self.callbacks.on_caption_changed)(id, text);
            self.caption_saved_label.set_text("Saved");
        }
    }

    fn flash_seek_hud(&self, is_forward: bool) {
        let lbl = if is_forward {
            self.seek_hud_right.clone()
        } else {
            self.seek_hud_left.clone()
        };
        lbl.set_visible(true);
        glib::timeout_add_local_once(Duration::from_millis(550), move || {
            lbl.set_visible(false);
        });
    }

    fn wire_events(
        &self,
        speed_hover_box: &gtk4::Box,
        heart_pill_box: &gtk4::Box,
        heart_minus_btn: &gtk4::Button,
        heart_reset_btn: &gtk4::Button,
    ) {
        {
            let v = self.clone();
            self.close_btn.connect_clicked(move |_| v.close());
        }

        // Transform controls.
        {
            let v = self.clone();
            self.rot_left_btn.connect_clicked(move |_| v.rotate_by(-90));
        }
        {
            let v = self.clone();
            self.rot_right_btn.connect_clicked(move |_| v.rotate_by(90));
        }
        {
            let v = self.clone();
            self.flip_h_btn.connect_clicked(move |_| v.toggle_flip_h());
        }
        {
            let v = self.clone();
            self.flip_v_btn.connect_clicked(move |_| v.toggle_flip_v());
        }

        // Zoom controls (- / 100% reset / +).
        {
            let v = self.clone();
            self.zoom_out_btn
                .connect_clicked(move |_| v.zoom_by(1.0 / ZOOM_STEP_FACTOR));
        }
        {
            let v = self.clone();
            self.zoom_reset_btn.connect_clicked(move |_| v.reset_zoom());
        }
        {
            let v = self.clone();
            self.zoom_in_btn
                .connect_clicked(move |_| v.zoom_by(ZOOM_STEP_FACTOR));
        }

        // Left-click & drag on media -> draw selection box & zoom directly into that region!
        {
            let drag = gtk4::GestureDrag::new();
            drag.set_button(1);
            let v_begin = self.clone();
            drag.connect_drag_begin(move |_, x, y| {
                v_begin.drag_sel.set(DragSelection {
                    active: false,
                    start_x: x,
                    start_y: y,
                    cur_x: x,
                    cur_y: y,
                });
            });
            let v_upd = self.clone();
            drag.connect_drag_update(move |_, ox, oy| {
                let mut sel = v_upd.drag_sel.get();
                sel.cur_x = sel.start_x + ox;
                sel.cur_y = sel.start_y + oy;
                if ox.abs() >= MIN_DRAG_PX || oy.abs() >= MIN_DRAG_PX {
                    sel.active = true;
                }
                v_upd.drag_sel.set(sel);
                if sel.active {
                    v_upd.selection_canvas.queue_draw();
                }
            });
            let v_end = self.clone();
            drag.connect_drag_end(move |_, ox, oy| {
                let sel = v_end.drag_sel.get();
                v_end.drag_sel.set(DragSelection::default());
                v_end.selection_canvas.queue_draw();
                if sel.active {
                    let end_x = sel.start_x + ox;
                    let end_y = sel.start_y + oy;
                    v_end.zoom_to_stage_rect(sel.start_x, sel.start_y, end_x, end_y);
                }
            });
            self.media_stack.add_controller(drag);
        }

        // Focus Mode button.
        {
            let v = self.clone();
            self.focus_btn
                .connect_clicked(move |_| v.toggle_focus_mode());
        }

        // Scale Mode button.
        {
            let v = self.clone();
            self.scale_mode_btn
                .connect_clicked(move |_| v.cycle_scale_mode());
        }

        // Caption toggle button.
        {
            let v = self.clone();
            self.caption_toggle_btn
                .connect_clicked(move |_| v.toggle_caption());
        }

        // Prev / Next buttons.
        {
            let v = self.clone();
            self.prev_btn.connect_clicked(move |_| v.prev());
        }
        {
            let v = self.clone();
            self.next_btn.connect_clicked(move |_| v.next());
        }

        // Clicking dimmed scrim outside the stage closes lightbox.
        {
            let click = gtk4::GestureClick::new();
            let v = self.clone();
            let stage_ref = self.stage_overlay.clone();
            let top_ref = self.top_chrome_bar.clone();
            let cap_ref = self.caption_revealer.clone();
            click.connect_released(move |_, _, x, y| {
                if v.focus_mode.get() {
                    return;
                }
                let picked = v.root.pick(x, y, gtk4::PickFlags::DEFAULT);
                let inside = picked.as_ref().is_some_and(|w| {
                    w == &stage_ref
                        || w.is_ancestor(&stage_ref)
                        || w == &top_ref
                        || w.is_ancestor(&top_ref)
                        || w == &cap_ref
                        || w.is_ancestor(&cap_ref)
                });
                if !inside {
                    v.close();
                }
            });
            self.root.add_controller(click);
        }

        // Scroll wheel on stage: scroll down -> next, scroll up -> prev.
        {
            let scroll = gtk4::EventControllerScroll::new(
                gtk4::EventControllerScrollFlags::VERTICAL,
            );
            let v = self.clone();
            scroll.connect_scroll(move |_, _dx, dy| {
                if !v.is_open.get() {
                    return glib::Propagation::Proceed;
                }
                if v.current_kind() == Some(MediaKind::Image)
                    && v.scale_mode.get() == ScaleMode::Original
                {
                    return glib::Propagation::Proceed;
                }
                if dy.abs() < 0.05 {
                    return glib::Propagation::Proceed;
                }
                let now = Instant::now();
                if now.duration_since(v.last_scroll_nav.get()) < Duration::from_millis(140) {
                    return glib::Propagation::Stop;
                }
                v.last_scroll_nav.set(now);
                if dy > 0.0 {
                    v.next();
                } else {
                    v.prev();
                }
                glib::Propagation::Stop
            });
            self.stage_overlay.add_controller(scroll);
        }

        // YouTube-style double left-click on video: left half -> -10s, right half -> +10s.
        {
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            let v = self.clone();
            click.connect_pressed(move |_, n_press, x, _y| {
                if n_press == 2 && v.current_kind() == Some(MediaKind::Video) {
                    let w = v.video_player.widget().width() as f64;
                    if w > 0.0 {
                        if x < w * 0.5 {
                            v.video_player.seek_relative(-10.0);
                            v.flash_seek_hud(false);
                        } else {
                            v.video_player.seek_relative(10.0);
                            v.flash_seek_hud(true);
                        }
                    }
                }
            });
            self.video_player.widget().add_controller(click);
        }

        // Video Play / Pause.
        {
            let v = self.clone();
            self.play_pause_btn.connect_clicked(move |btn| {
                let paused = v.video_player.toggle_pause();
                btn.set_label(if paused { "▶" } else { "⏸" });
            });
        }

        // Auto-collapsible hover playback speed controls!
        {
            let motion = gtk4::EventControllerMotion::new();
            let rev_enter = self.speed_revealer.clone();
            motion.connect_enter(move |_, _, _| {
                rev_enter.set_reveal_child(true);
            });
            let rev_leave = self.speed_revealer.clone();
            motion.connect_leave(move |_| {
                rev_leave.set_reveal_child(false);
            });
            speed_hover_box.add_controller(motion);
        }
        {
            let v = self.clone();
            self.speed_main_btn.connect_clicked(move |_| {
                // Clicking main speed button resets to 1x (or toggles revealer on touch).
                if (v.current_speed.get() - 1.0).abs() > 0.01 {
                    v.apply_speed(1.0);
                } else {
                    v.speed_revealer
                        .set_reveal_child(!v.speed_revealer.reveals_child());
                }
            });
        }
        for (sp, btn) in self.speed_preset_btns.iter() {
            let v = self.clone();
            let target_sp = *sp;
            btn.connect_clicked(move |_| {
                v.apply_speed(target_sp);
                v.speed_revealer.set_reveal_child(false);
            });
        }

        // Video Mute toggle.
        {
            let v = self.clone();
            self.mute_btn.connect_clicked(move |btn| {
                let muted = v.video_player.toggle_mute();
                btn.set_label(if muted { "🔇" } else { "🔊" });
            });
        }

        // Video Seek scrubber.
        {
            let v = self.clone();
            self.seek_scale.connect_value_changed(move |scale| {
                if v.updating_slider.get() {
                    return;
                }
                v.video_player.seek_absolute(scale.value());
            });
        }

        // Heart main click (+1), minus (-1, min 0), reset (0).
        {
            let v = self.clone();
            self.heart_main_btn
                .connect_clicked(move |_| v.adjust_hearts(1, false));
        }
        {
            let v = self.clone();
            heart_minus_btn.connect_clicked(move |_| v.adjust_hearts(-1, false));
        }
        {
            let v = self.clone();
            heart_reset_btn.connect_clicked(move |_| v.adjust_hearts(0, true));
        }

        // Collapsible hover reveal for unlike / reset on heart pill.
        {
            let motion = gtk4::EventControllerMotion::new();
            let v_enter = self.clone();
            motion.connect_enter(move |_, _, _| {
                let has_hearts = v_enter
                    .items
                    .borrow()
                    .get(v_enter.current_index.get())
                    .is_some_and(|i| i.hearts > 0);
                if has_hearts {
                    v_enter.heart_revealer.set_reveal_child(true);
                }
            });
            let v_leave = self.clone();
            motion.connect_leave(move |_| {
                v_leave.heart_revealer.set_reveal_child(false);
            });
            heart_pill_box.add_controller(motion);
        }

        // Caption save on Enter and on text changes.
        {
            let v = self.clone();
            self.caption_entry.connect_activate(move |_| {
                v.flush_caption();
                v.close_btn.grab_focus();
            });
        }
        {
            let v = self.clone();
            self.caption_entry.connect_changed(move |_| {
                if !v.updating_caption.get() {
                    v.flush_caption();
                }
            });
        }

        // Periodic tick.
        {
            let v = self.clone();
            glib::timeout_add_local(Duration::from_millis(80), move || {
                if !v.is_open.get() {
                    return glib::ControlFlow::Continue;
                }

                let decoded = v.pending_image.lock().unwrap().take();
                if let Some(res) = decoded {
                    if res.gen == v.image_gen.get() {
                        *v.current_image_raw.borrow_mut() = Some(res.image);
                        v.apply_current_transform();
                    }
                }

                if v.current_kind() == Some(MediaKind::Video) {
                    let now = Instant::now();
                    if now.duration_since(v.last_video_poll.get()) >= Duration::from_millis(250) {
                        v.last_video_poll.set(now);
                        let (pos, dur, paused) = v.video_player.playback_state();
                        v.play_pause_btn
                            .set_label(if paused { "▶" } else { "⏸" });
                        if dur > 0.0 {
                            v.time_label.set_text(&format!(
                                "{} / {}",
                                format_duration(pos),
                                format_duration(dur)
                            ));
                            v.updating_slider.set(true);
                            v.seek_scale.set_range(0.0, dur);
                            v.seek_scale.set_value(pos.min(dur));
                            v.updating_slider.set(false);
                        }
                    }
                }

                glib::ControlFlow::Continue
            });
        }
    }
}

fn format_speed(sp: f64) -> String {
    if (sp - sp.round()).abs() < 0.01 {
        format!("{}×", sp as i32)
    } else {
        format!("{sp}×")
    }
}

fn transform_rgba_image(src: &RgbaImage, rotation_deg: i32, flip_h: bool, flip_v: bool) -> RgbaImage {
    let mut img = match rotation_deg.rem_euclid(360) {
        90 => image::imageops::rotate90(src),
        180 => image::imageops::rotate180(src),
        270 => image::imageops::rotate270(src),
        _ => src.clone(),
    };
    if flip_h {
        image::imageops::flip_horizontal_in_place(&mut img);
    }
    if flip_v {
        image::imageops::flip_vertical_in_place(&mut img);
    }
    img
}
