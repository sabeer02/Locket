#![allow(non_camel_case_types, dead_code)]

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double, c_int, c_void};
use std::ptr;
use std::sync::{Arc, OnceLock};

use crate::model::SubtitleTrack;

#[repr(C)]
pub struct mpv_handle {
    _private: [u8; 0],
}

#[repr(C)]
pub struct mpv_render_context {
    _private: [u8; 0],
}

pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_COMMAND_REPLY: c_int = 5;

pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

pub const GL_FRAMEBUFFER_BINDING: u32 = 0x8CA6;

#[repr(C)]
pub struct mpv_event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_render_param {
    pub type_: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_init_params {
    pub get_proc_address:
        Option<unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_fbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

type MpvRenderUpdateFn = unsafe extern "C" fn(cb_ctx: *mut c_void);

extern "C" {
    fn mpv_create() -> *mut mpv_handle;
    fn mpv_initialize(ctx: *mut mpv_handle) -> c_int;
    fn mpv_terminate_destroy(ctx: *mut mpv_handle);
    fn mpv_set_option_string(
        ctx: *mut mpv_handle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int;
    fn mpv_command_async(
        ctx: *mut mpv_handle,
        reply_userdata: u64,
        args: *const *const c_char,
    ) -> c_int;
    fn mpv_wait_event(ctx: *mut mpv_handle, timeout: c_double) -> *mut mpv_event;
    fn mpv_set_property(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    fn mpv_set_property_string(
        ctx: *mut mpv_handle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int;
    fn mpv_get_property(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    fn mpv_free(data: *mut c_void);
    fn mpv_render_context_create(
        res: *mut *mut mpv_render_context,
        mpv: *mut mpv_handle,
        params: *mut mpv_render_param,
    ) -> c_int;
    fn mpv_render_context_set_update_callback(
        ctx: *mut mpv_render_context,
        callback: Option<MpvRenderUpdateFn>,
        callback_ctx: *mut c_void,
    );
    fn mpv_render_context_update(ctx: *mut mpv_render_context) -> u64;
    fn mpv_render_context_render(
        ctx: *mut mpv_render_context,
        params: *mut mpv_render_param,
    ) -> c_int;
    fn mpv_render_context_free(ctx: *mut mpv_render_context);

    static epoxy_glGetIntegerv: unsafe extern "C" fn(pname: u32, data: *mut i32);
}

type EglGetProcAddrFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;

struct GlResolvers {
    egl: Option<EglGetProcAddrFn>,
    glx: Option<EglGetProcAddrFn>,
}

unsafe impl Send for GlResolvers {}
unsafe impl Sync for GlResolvers {}

fn gl_resolvers() -> &'static GlResolvers {
    static RESOLVERS: OnceLock<GlResolvers> = OnceLock::new();
    RESOLVERS.get_or_init(|| unsafe {
        let mut egl = None;
        let egl_lib = libc::dlopen(
            c"libEGL.so.1".as_ptr(),
            libc::RTLD_LAZY | libc::RTLD_LOCAL,
        );
        if !egl_lib.is_null() {
            let sym = libc::dlsym(egl_lib, c"eglGetProcAddress".as_ptr());
            if !sym.is_null() {
                egl = Some(std::mem::transmute::<*mut c_void, EglGetProcAddrFn>(sym));
            }
        }

        let mut glx = None;
        let gl_lib = libc::dlopen(
            c"libGL.so.1".as_ptr(),
            libc::RTLD_LAZY | libc::RTLD_LOCAL,
        );
        if !gl_lib.is_null() {
            let sym = libc::dlsym(gl_lib, c"glXGetProcAddressARB".as_ptr());
            if !sym.is_null() {
                glx = Some(std::mem::transmute::<*mut c_void, EglGetProcAddrFn>(sym));
            }
        }

        GlResolvers { egl, glx }
    })
}

unsafe extern "C" fn get_proc_address_cb(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if name.is_null() {
        return ptr::null_mut();
    }
    let res = gl_resolvers();
    if let Some(egl_fn) = res.egl {
        let p = egl_fn(name);
        if !p.is_null() {
            return p;
        }
    }
    if let Some(glx_fn) = res.glx {
        let p = glx_fn(name);
        if !p.is_null() {
            return p;
        }
    }
    libc::dlsym(libc::RTLD_DEFAULT, name)
}

unsafe extern "C" fn render_update_trampoline(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let cb = &*(cb_ctx as *const Arc<dyn Fn() + Send + Sync>);
    cb();
}

pub struct MpvPlayer {
    handle: *mut mpv_handle,
    render_ctx: *mut mpv_render_context,
    update_cb_box: *mut Arc<dyn Fn() + Send + Sync>,
}

impl MpvPlayer {
    pub fn new() -> Result<Self, String> {
        unsafe {
            // libmpv strictly requires LC_NUMERIC=C when embedded inside GTK apps.
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());

            let handle = mpv_create();
            if handle.is_null() {
                return Err("mpv_create failed".to_string());
            }

            // Tuned for smooth 4K60 playback on integrated GPUs & 2 GB RAM systems.
            let options = [
                ("vo", "libmpv"),
                ("hwdec", "auto-safe"),
                ("vd-lavc-threads", "0"),
                ("vd-lavc-dr", "yes"),
                ("framedrop", "vo"),
                ("video-sync", "audio"),
                ("scale", "bilinear"),
                ("cscale", "bilinear"),
                ("dscale", "bilinear"),
                ("tscale", "nearest"),
                ("sws-fast", "yes"),
                ("dither-depth", "no"),
                ("correct-downscaling", "no"),
                ("sigmoid-upscaling", "no"),
                ("cache", "yes"),
                ("demuxer-max-bytes", "32MiB"),
                ("demuxer-max-back-bytes", "8MiB"),
                ("keep-open", "yes"),
                ("osc", "no"),
                ("osd-level", "0"),
                ("load-scripts", "no"),
                ("ytdl", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("terminal", "no"),
                ("msg-level", "all=error"),
            ];
            for (k, v) in options {
                let ck = CString::new(k).unwrap();
                let cv = CString::new(v).unwrap();
                mpv_set_option_string(handle, ck.as_ptr(), cv.as_ptr());
            }

            let rc = mpv_initialize(handle);
            if rc < 0 {
                mpv_terminate_destroy(handle);
                return Err(format!("mpv_initialize failed with code {rc}"));
            }

            Ok(Self {
                handle,
                render_ctx: ptr::null_mut(),
                update_cb_box: ptr::null_mut(),
            })
        }
    }

    /// Must be called with an active OpenGL context (inside GtkGLArea::realize).
    pub fn init_gl_render(&mut self, on_update: Arc<dyn Fn() + Send + Sync>) -> Result<(), String> {
        if !self.render_ctx.is_null() {
            return Ok(());
        }
        unsafe {
            let api_type = CString::new("opengl").unwrap();
            let mut gl_init = mpv_opengl_init_params {
                get_proc_address: Some(get_proc_address_cb),
                get_proc_address_ctx: ptr::null_mut(),
            };
            let mut params = [
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_API_TYPE,
                    data: api_type.as_ptr() as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                    data: (&mut gl_init as *mut mpv_opengl_init_params) as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];

            let mut rctx: *mut mpv_render_context = ptr::null_mut();
            let rc = mpv_render_context_create(&mut rctx, self.handle, params.as_mut_ptr());
            if rc < 0 || rctx.is_null() {
                return Err(format!("mpv_render_context_create failed ({rc})"));
            }

            let boxed = Box::into_raw(Box::new(on_update));
            mpv_render_context_set_update_callback(
                rctx,
                Some(render_update_trampoline),
                boxed as *mut c_void,
            );
            self.render_ctx = rctx;
            self.update_cb_box = boxed;
            Ok(())
        }
    }

    /// Checks whether libmpv has a newly decoded frame ready to present.
    pub fn poll_update_frame(&self) -> bool {
        if self.render_ctx.is_null() {
            return false;
        }
        unsafe { (mpv_render_context_update(self.render_ctx) & MPV_RENDER_UPDATE_FRAME) != 0 }
    }

    /// Must be called inside GtkGLArea::render with active GL context.
    /// Uses non-blocking target-time rendering so GTK4's Wayland main thread NEVER stalls.
    pub fn render_current_fbo(&self, width: i32, height: i32) {
        if self.render_ctx.is_null() || width <= 0 || height <= 0 {
            return;
        }
        unsafe {
            let mut fbo_id: i32 = 0;
            (epoxy_glGetIntegerv)(GL_FRAMEBUFFER_BINDING, &mut fbo_id);

            let mut fbo = mpv_opengl_fbo {
                fbo: fbo_id,
                w: width,
                h: height,
                internal_format: 0,
            };
            let mut flip_y: c_int = 1;
            let mut block_target: c_int = 0;
            let mut params = [
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_OPENGL_FBO,
                    data: (&mut fbo as *mut mpv_opengl_fbo) as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_FLIP_Y,
                    data: (&mut flip_y as *mut c_int) as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                    data: (&mut block_target as *mut c_int) as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let _ = mpv_render_context_render(self.render_ctx, params.as_mut_ptr());
        }
    }

    /// Must be called while GL context is current (GtkGLArea::unrealize).
    pub fn free_render_context(&mut self) {
        unsafe {
            if !self.render_ctx.is_null() {
                mpv_render_context_set_update_callback(self.render_ctx, None, ptr::null_mut());
                mpv_render_context_free(self.render_ctx);
                self.render_ctx = ptr::null_mut();
            }
            if !self.update_cb_box.is_null() {
                let _ = Box::from_raw(self.update_cb_box);
                self.update_cb_box = ptr::null_mut();
            }
        }
    }

    /// Loads a file, replacing the current one. `subtitle` is an optional external
    /// subtitle file that belongs to this file only.
    pub fn load_file(
        &self,
        path: &str,
        loop_inf: bool,
        muted: bool,
        subtitle: Option<&str>,
        subtitles_visible: bool,
        selected_sid: Option<i64>,
    ) {
        self.set_transform(0, false, false);
        self.set_zoom_pan(1.0, 0.5, 0.5);
        self.set_string_prop("loop-file", if loop_inf { "inf" } else { "no" });
        self.set_flag_prop("mute", muted);
        self.set_flag_prop("pause", false);
        self.set_double_prop("speed", 1.0);
        // Reset track choice and external files so subtitles never leak into the next video.
        // `append` takes the path verbatim, so ':' in file names is safe.
        self.command(&["change-list", "sub-files", "clr", ""]);
        if let Some(sub) = subtitle {
            self.command(&["change-list", "sub-files", "append", sub]);
            self.set_string_prop("sid", "auto");
        } else {
            match selected_sid {
                Some(0) => self.set_string_prop("sid", "no"),
                Some(id) if id > 0 => self.set_string_prop("sid", &id.to_string()),
                _ => self.set_string_prop("sid", "auto"),
            }
        }
        self.set_subtitles_visible(subtitles_visible);
        self.command(&["loadfile", path, "replace"]);
    }

    /// Queries all subtitle tracks (embedded and external) currently known to libmpv.
    pub fn list_subtitle_tracks(&self) -> Vec<SubtitleTrack> {
        let count = self.get_int_prop("track-list/count").unwrap_or(0);
        if count <= 0 {
            return Vec::new();
        }
        let mut tracks = Vec::new();
        for i in 0..count {
            let kind = self.get_string_prop(&format!("track-list/{i}/type"));
            if kind.as_deref() != Some("sub") {
                continue;
            }
            let Some(id) = self.get_int_prop(&format!("track-list/{i}/id")) else {
                continue;
            };
            tracks.push(SubtitleTrack {
                id,
                title: self.get_string_prop(&format!("track-list/{i}/title")),
                lang: self.get_string_prop(&format!("track-list/{i}/lang")),
                external: self
                    .get_flag_prop(&format!("track-list/{i}/external"))
                    .unwrap_or(false),
                external_filename: self
                    .get_string_prop(&format!("track-list/{i}/external-filename")),
                selected: self
                    .get_flag_prop(&format!("track-list/{i}/selected"))
                    .unwrap_or(false),
            });
        }
        tracks
    }

    /// Selects a specific subtitle track ID, or disables subtitles when `None`.
    pub fn select_subtitle_track(&self, sid: Option<i64>) {
        match sid {
            Some(id) if id > 0 => {
                self.set_string_prop("sid", &id.to_string());
                self.set_subtitles_visible(true);
            }
            _ => {
                self.set_string_prop("sid", "no");
            }
        }
    }

    /// Removes an external subtitle track by its mpv track ID.
    pub fn remove_external_subtitle(&self, sid: i64) {
        if sid > 0 {
            self.command(&["sub-remove", &sid.to_string()]);
        }
    }

    /// Adds and selects a subtitle file for the current video. The outcome arrives later
    /// from `drain_command_replies` under the same non-zero `token`.
    pub fn add_subtitle(&self, path: &str, token: u64) -> bool {
        self.command_with_reply(&["sub-add", path, "select"], token)
    }

    pub fn set_subtitles_visible(&self, visible: bool) {
        self.set_flag_prop("sub-visibility", visible);
    }

    /// True when any subtitle track (picked, sidecar or embedded) is selected.
    pub fn has_subtitle(&self) -> bool {
        self.get_int_prop("sid").is_some_and(|id| id > 0)
    }

    /// Vertical subtitle position in percent (100 = bottom of the video area).
    pub fn set_subtitle_position(&self, percent: f64) {
        self.set_double_prop("sub-pos", percent);
    }

    /// Empties mpv's event queue and returns `(token, succeeded)` for tracked commands.
    /// Must run regularly: mpv rejects new async commands once the queue is full.
    pub fn drain_command_replies(&self) -> Vec<(u64, bool)> {
        let mut replies = Vec::new();
        loop {
            // SAFETY: a zero timeout never blocks, and the returned pointer stays valid
            // until the next mpv_wait_event call on this handle.
            let (id, error, token) = unsafe {
                let ev = mpv_wait_event(self.handle, 0.0);
                if ev.is_null() {
                    break;
                }
                ((*ev).event_id, (*ev).error, (*ev).reply_userdata)
            };
            if id == MPV_EVENT_NONE {
                break;
            }
            if id == MPV_EVENT_COMMAND_REPLY && token != 0 {
                replies.push((token, error >= 0));
            }
        }
        replies
    }

    pub fn stop(&self) {
        self.command(&["stop"]);
    }

    pub fn set_pause(&self, paused: bool) {
        self.set_flag_prop("pause", paused);
    }

    pub fn is_paused(&self) -> bool {
        self.get_flag_prop("pause").unwrap_or(false)
    }

    pub fn eof_reached(&self) -> bool {
        self.get_flag_prop("eof-reached").unwrap_or(false)
    }

    pub fn restart(&self) {
        self.seek_absolute(0.0);
        self.set_pause(false);
    }

    pub fn toggle_pause(&self) -> bool {
        let next = !self.is_paused();
        self.set_pause(next);
        next
    }

    pub fn seek_relative(&self, secs: f64) {
        let arg = format!("{secs:.2}");
        self.command(&["seek", &arg, "relative"]);
    }

    pub fn seek_absolute(&self, secs: f64) {
        let arg = format!("{:.2}", secs.max(0.0));
        self.command(&["seek", &arg, "absolute"]);
    }

    pub fn set_speed(&self, speed: f64) {
        self.set_double_prop("speed", speed);
    }

    pub fn set_mute(&self, muted: bool) {
        self.set_flag_prop("mute", muted);
    }

    pub fn is_muted(&self) -> bool {
        self.get_flag_prop("mute").unwrap_or(false)
    }

    pub fn set_scaling(&self, fill_screen: bool, original_resolution: bool) {
        if original_resolution {
            self.set_double_prop("panscan", 0.0);
            self.set_string_prop("video-unscaled", "yes");
        } else if fill_screen {
            self.set_string_prop("video-unscaled", "no");
            self.set_double_prop("panscan", 1.0);
        } else {
            self.set_string_prop("video-unscaled", "no");
            self.set_double_prop("panscan", 0.0);
        }
    }

    /// Sets video rotation (0, 90, 180, 270 degrees clockwise) and horizontal/vertical flip.
    pub fn set_transform(&self, rotation_deg: i32, flip_h: bool, flip_v: bool) {
        let deg = ((rotation_deg % 360) + 360) % 360;
        self.set_string_prop("video-rotate", &deg.to_string());
        let vf = match (flip_h, flip_v) {
            (false, false) => "",
            (true, false) => "hflip",
            (false, true) => "vflip",
            (true, true) => "hflip,vflip",
        };
        self.set_string_prop("vf", vf);
    }

    /// Sets GPU-accelerated video zoom (factor >= 1.0) centered on normalized (cx, cy) in [0, 1].
    pub fn set_zoom_pan(&self, zoom: f64, cx: f64, cy: f64) {
        let z = zoom.clamp(1.0, 8.0);
        let log2_z = z.log2();
        self.set_double_prop("video-zoom", log2_z);
        if z <= 1.001 {
            self.set_double_prop("video-pan-x", 0.0);
            self.set_double_prop("video-pan-y", 0.0);
        } else {
            let max_pan = (0.5 * (1.0 - 1.0 / z)).max(0.0);
            let pan_x = (0.5 - cx).clamp(-max_pan, max_pan);
            let pan_y = (0.5 - cy).clamp(-max_pan, max_pan);
            self.set_double_prop("video-pan-x", pan_x);
            self.set_double_prop("video-pan-y", pan_y);
        }
    }

    pub fn time_pos(&self) -> f64 {
        self.get_double_prop("time-pos").unwrap_or(0.0).max(0.0)
    }

    pub fn duration(&self) -> f64 {
        self.get_double_prop("duration").unwrap_or(0.0).max(0.0)
    }

    fn command(&self, args: &[&str]) {
        self.command_with_reply(args, 0);
    }

    fn command_with_reply(&self, args: &[&str], token: u64) -> bool {
        let cstrings: Vec<CString> = args
            .iter()
            .filter_map(|s| CString::new(*s).ok())
            .collect();
        if cstrings.len() != args.len() {
            return false;
        }
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(ptr::null());
        unsafe { mpv_command_async(self.handle, token, ptrs.as_ptr()) >= 0 }
    }

    fn set_string_prop(&self, name: &str, value: &str) {
        if let (Ok(cn), Ok(cv)) = (CString::new(name), CString::new(value)) {
            unsafe {
                let _ = mpv_set_property_string(self.handle, cn.as_ptr(), cv.as_ptr());
            }
        }
    }

    fn set_flag_prop(&self, name: &str, value: bool) {
        if let Ok(cn) = CString::new(name) {
            let mut flag: c_int = if value { 1 } else { 0 };
            unsafe {
                let _ = mpv_set_property(
                    self.handle,
                    cn.as_ptr(),
                    MPV_FORMAT_FLAG,
                    (&mut flag as *mut c_int) as *mut c_void,
                );
            }
        }
    }

    fn get_flag_prop(&self, name: &str) -> Option<bool> {
        let cn = CString::new(name).ok()?;
        let mut flag: c_int = 0;
        let rc = unsafe {
            mpv_get_property(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int) as *mut c_void,
            )
        };
        if rc >= 0 {
            Some(flag != 0)
        } else {
            None
        }
    }

    fn get_string_prop(&self, name: &str) -> Option<String> {
        let cn = CString::new(name).ok()?;
        let mut raw: *mut c_char = ptr::null_mut();
        let rc = unsafe {
            mpv_get_property(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_STRING,
                (&mut raw as *mut *mut c_char) as *mut c_void,
            )
        };
        if rc < 0 || raw.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(raw).to_string_lossy().into_owned() };
        unsafe {
            mpv_free(raw as *mut c_void);
        }
        Some(s)
    }

    fn get_int_prop(&self, name: &str) -> Option<i64> {
        let cn = CString::new(name).ok()?;
        let mut v: i64 = 0;
        let rc = unsafe {
            mpv_get_property(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut v as *mut i64) as *mut c_void,
            )
        };
        (rc >= 0).then_some(v)
    }

    fn set_double_prop(&self, name: &str, value: f64) {
        if let Ok(cn) = CString::new(name) {
            let mut v: c_double = value;
            unsafe {
                let _ = mpv_set_property(
                    self.handle,
                    cn.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    (&mut v as *mut c_double) as *mut c_void,
                );
            }
        }
    }

    fn get_double_prop(&self, name: &str) -> Option<f64> {
        let cn = CString::new(name).ok()?;
        let mut v: c_double = 0.0;
        let rc = unsafe {
            mpv_get_property(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut v as *mut c_double) as *mut c_void,
            )
        };
        if rc >= 0 {
            Some(v)
        } else {
            None
        }
    }

    pub fn api_summary() -> &'static str {
        let _ = CStr::from_bytes_with_nul(b"libmpv2\0");
        "libmpv2"
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        self.free_render_context();
        unsafe {
            if !self.handle.is_null() {
                mpv_terminate_destroy(self.handle);
                self.handle = ptr::null_mut();
            }
        }
    }
}
