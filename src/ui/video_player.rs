use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gtk4::glib;
use gtk4::prelude::*;

use crate::model::SubtitleTrack;
use crate::mpv_ffi::MpvPlayer;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScaleMode {
    Fit,
    Fill,
    Original,
}

#[derive(Clone)]
struct LoadRequest {
    path: String,
    loop_inf: bool,
    muted: bool,
    subtitle: Option<String>,
    subtitles_visible: bool,
    selected_sid: Option<i64>,
}

impl LoadRequest {
    fn apply(&self, mpv: &MpvPlayer) {
        mpv.load_file(
            &self.path,
            self.loop_inf,
            self.muted,
            self.subtitle.as_deref(),
            self.subtitles_visible,
            self.selected_sid,
        );
    }
}

#[derive(Clone)]
pub struct VideoPlayerWidget {
    gl_area: gtk4::GLArea,
    player: Rc<RefCell<Option<MpvPlayer>>>,
    pending_load: Rc<RefCell<Option<LoadRequest>>>,
    pending_scale: Rc<RefCell<ScaleMode>>,
}

impl VideoPlayerWidget {
    pub fn new() -> Self {
        let gl_area = gtk4::GLArea::new();
        gl_area.set_hexpand(true);
        gl_area.set_vexpand(true);
        gl_area.set_auto_render(false);
        gl_area.set_has_depth_buffer(false);
        gl_area.set_has_stencil_buffer(false);

        let player: Rc<RefCell<Option<MpvPlayer>>> = Rc::new(RefCell::new(None));
        let pending_load: Rc<RefCell<Option<LoadRequest>>> = Rc::new(RefCell::new(None));
        let pending_scale = Rc::new(RefCell::new(ScaleMode::Fit));
        let frame_dirty = Arc::new(AtomicBool::new(false));

        // VSync-aligned frame pump: checks mpv update flag cleanly without blocking GTK main loop.
        {
            let dirty_tick = Arc::clone(&frame_dirty);
            let player_tick = Rc::clone(&player);
            gl_area.add_tick_callback(move |area, _clock| {
                if dirty_tick.swap(false, Ordering::AcqRel) {
                    if let Some(ref mpv) = *player_tick.borrow() {
                        if mpv.poll_update_frame() {
                            area.queue_render();
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
        }

        // Realize: create libmpv + OpenGL render context once the GLArea context is ready.
        {
            let player_cl = Rc::clone(&player);
            let pending_load_cl = Rc::clone(&pending_load);
            let pending_scale_cl = Rc::clone(&pending_scale);
            let dirty_cb = Arc::clone(&frame_dirty);

            gl_area.connect_realize(move |area| {
                area.make_current();
                if area.error().is_some() {
                    return;
                }

                let mut slot = player_cl.borrow_mut();
                if slot.is_none() {
                    match MpvPlayer::new() {
                        Ok(mut mpv) => {
                            let dirty_flag = Arc::clone(&dirty_cb);
                            let on_update: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                                dirty_flag.store(true, Ordering::Release);
                            });

                            if let Err(err) = mpv.init_gl_render(on_update) {
                                eprintln!("mpv GL init error: {err}");
                                return;
                            }

                            apply_scale(&mpv, *pending_scale_cl.borrow());
                            if let Some(req) = pending_load_cl.borrow_mut().take() {
                                req.apply(&mpv);
                            }
                            *slot = Some(mpv);
                        }
                        Err(err) => {
                            eprintln!("mpv init error: {err}");
                        }
                    }
                }
            });
        }

        // Render: draw latest frame into GTK4's active FBO (non-blocking!).
        {
            let player_cl = Rc::clone(&player);
            gl_area.connect_render(move |area, _ctx| {
                let scale = area.scale_factor().max(1);
                let w = area.width() * scale;
                let h = area.height() * scale;
                if let Some(ref mpv) = *player_cl.borrow() {
                    mpv.render_current_fbo(w, h);
                }
                glib::Propagation::Stop
            });
        }

        // Unrealize: free OpenGL render context cleanly while GL context is still alive.
        {
            let player_cl = Rc::clone(&player);
            gl_area.connect_unrealize(move |area| {
                area.make_current();
                if let Some(ref mut mpv) = *player_cl.borrow_mut() {
                    mpv.free_render_context();
                }
                player_cl.borrow_mut().take();
            });
        }

        Self {
            gl_area,
            player,
            pending_load,
            pending_scale,
        }
    }

    pub fn widget(&self) -> &gtk4::GLArea {
        &self.gl_area
    }

    pub fn load_video(
        &self,
        path: &str,
        subtitle: Option<&str>,
        subtitles_visible: bool,
        selected_sid: Option<i64>,
    ) {
        self.load_internal(LoadRequest {
            path: path.to_string(),
            loop_inf: false,
            muted: false,
            subtitle: subtitle.map(str::to_string),
            subtitles_visible,
            selected_sid,
        });
    }

    pub fn load_gif(&self, path: &str) {
        self.load_internal(LoadRequest {
            path: path.to_string(),
            loop_inf: true,
            muted: true,
            subtitle: None,
            subtitles_visible: false,
            selected_sid: None,
        });
    }

    fn load_internal(&self, req: LoadRequest) {
        if let Some(ref mpv) = *self.player.borrow() {
            req.apply(mpv);
            apply_scale(mpv, *self.pending_scale.borrow());
            self.gl_area.queue_render();
        } else {
            *self.pending_load.borrow_mut() = Some(req);
        }
    }

    /// Starts loading a subtitle file; see `MpvPlayer::add_subtitle`.
    pub fn add_subtitle(&self, path: &str, token: u64) -> bool {
        self.player
            .borrow()
            .as_ref()
            .is_some_and(|mpv| mpv.add_subtitle(path, token))
    }

    pub fn list_subtitle_tracks(&self) -> Vec<SubtitleTrack> {
        self.player
            .borrow()
            .as_ref()
            .map(|mpv| mpv.list_subtitle_tracks())
            .unwrap_or_default()
    }

    pub fn select_subtitle_track(&self, sid: Option<i64>) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.select_subtitle_track(sid);
        }
    }

    pub fn remove_external_subtitle(&self, sid: i64) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.remove_external_subtitle(sid);
        }
    }

    pub fn set_subtitles_visible(&self, visible: bool) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.set_subtitles_visible(visible);
        }
    }

    pub fn has_subtitle(&self) -> bool {
        self.player
            .borrow()
            .as_ref()
            .is_some_and(|mpv| mpv.has_subtitle())
    }

    pub fn set_subtitle_position(&self, percent: f64) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.set_subtitle_position(percent);
        }
    }

    pub fn drain_command_replies(&self) -> Vec<(u64, bool)> {
        self.player
            .borrow()
            .as_ref()
            .map(|mpv| mpv.drain_command_replies())
            .unwrap_or_default()
    }

    pub fn stop(&self) {
        *self.pending_load.borrow_mut() = None;
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.stop();
        }
    }

    pub fn toggle_pause(&self) -> bool {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.toggle_pause()
        } else {
            false
        }
    }

    pub fn seek_relative(&self, secs: f64) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.seek_relative(secs);
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.seek_absolute(secs);
        }
    }

    pub fn set_speed(&self, speed: f64) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.set_speed(speed);
        }
    }

    pub fn toggle_mute(&self) -> bool {
        if let Some(ref mpv) = *self.player.borrow() {
            let next = !mpv.is_muted();
            mpv.set_mute(next);
            next
        } else {
            false
        }
    }

    pub fn set_scale_mode(&self, mode: ScaleMode) {
        *self.pending_scale.borrow_mut() = mode;
        if let Some(ref mpv) = *self.player.borrow() {
            apply_scale(mpv, mode);
            self.gl_area.queue_render();
        }
    }

    pub fn set_transform(&self, rotation_deg: i32, flip_h: bool, flip_v: bool) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.set_transform(rotation_deg, flip_h, flip_v);
            self.gl_area.queue_render();
        }
    }

    pub fn set_zoom_pan(&self, zoom: f64, cx: f64, cy: f64) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.set_zoom_pan(zoom, cx, cy);
            self.gl_area.queue_render();
        }
    }

    pub fn restart(&self) {
        if let Some(ref mpv) = *self.player.borrow() {
            mpv.restart();
            self.gl_area.queue_render();
        }
    }

    pub fn playback_state(&self) -> (f64, f64, bool, bool) {
        if let Some(ref mpv) = *self.player.borrow() {
            (
                mpv.time_pos(),
                mpv.duration(),
                mpv.is_paused(),
                mpv.eof_reached(),
            )
        } else {
            (0.0, 0.0, true, false)
        }
    }
}

fn apply_scale(mpv: &MpvPlayer, mode: ScaleMode) {
    match mode {
        ScaleMode::Fit => mpv.set_scaling(false, false),
        ScaleMode::Fill => mpv.set_scaling(true, false),
        ScaleMode::Original => mpv.set_scaling(false, true),
    }
}
