use crate::custom_plugin::PluginFrameSlot;
#[cfg(not(target_os = "windows"))]
use crate::gl::EglHeadlessContext;
use crate::gl::{self, GlFns};
use crate::renderer::Renderer;
use crate::state::AppState;
use std::collections::VecDeque;
#[cfg(target_os = "windows")]
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex};
#[cfg(target_os = "windows")]
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) fn apply_low_mode_to_state(st: &mut AppState, is_low: bool) {
    st.low_mode = is_low;
    st.quiet_snow.set_low_mode(is_low);
    st.claymorph.set_low_mode(is_low);
    st.liquidglass.set_low_mode(is_low);
    st.neobrutalism.set_low_mode(is_low);
    st.solar_system.set_low_mode(is_low);
    st.thinking_orbs.set_low_mode(is_low);
    st.ai_mascots.set_low_mode(is_low);
    st.cat_shore.set_low_mode(is_low);
    st.persephone.set_low_mode(is_low);
    st.eye_within_words.set_low_mode(is_low);
    st.cosmic_eye.set_low_mode(is_low);
    st.ascii_clownfish.set_low_mode(is_low);
    st.ascii_jellyfish.set_low_mode(is_low);
    st.ascii_shark.set_low_mode(is_low);
    st.ascii_lotus.set_low_mode(is_low);
    st.ascii_cat_knight.set_low_mode(is_low);
    st.turkish_flag.set_low_mode(is_low);
    st.lull_focus.set_low_mode(is_low);
    st.lily.set_low_mode(is_low);
    st.lavalamp.set_low_mode(is_low);
}

pub(crate) fn flip_rgba_vertical(src: &[u8], dst: &mut [u8], width: usize, height: usize) {
    let row_bytes = width * 4;
    for y in 0..height {
        let src_off = (height - 1 - y) * row_bytes;
        let dst_off = y * row_bytes;
        dst[dst_off..dst_off + row_bytes].copy_from_slice(&src[src_off..src_off + row_bytes]);
    }
}

pub(crate) unsafe fn restore_host_gl_state(gl: &GlFns, target_fbo: gl::GLuint) {
    (gl.Disable)(gl::GL_SCISSOR_TEST);
    (gl.Disable)(gl::GL_DEPTH_TEST);
    (gl.Disable)(gl::GL_CULL_FACE);
    (gl.Disable)(gl::GL_BLEND);
    (gl.DepthMask)(gl::GL_TRUE);
    (gl.BindVertexArray)(0);
    (gl.BindBuffer)(gl::GL_ARRAY_BUFFER, 0);
    (gl.UseProgram)(0);
    (gl.ActiveTexture)(gl::GL_TEXTURE0);
    (gl.BindTexture)(gl::GL_TEXTURE_2D, 0);
    (gl.PixelStorei)(gl::GL_UNPACK_ALIGNMENT, 4);
    (gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, target_fbo);
}

pub(crate) const ENGINE_CMD_QUEUE_CAP: usize = 512;
pub(crate) const ENGINE_OUTBOX_CAP: usize = 128;

pub(crate) const MIN_DIM_PX: i32 = 64;
pub(crate) const MAX_DIM_PX: u32 = 16_384;
/// Upper bound on framebuffer pixel count (64 MP -> 256 MiB RGBA8, safely under `i32::MAX`).
pub(crate) const MAX_PIXELS: u64 = 64_000_000;
pub(crate) const MIN_DPI_SCALE: f32 = 0.5;
pub(crate) const MAX_DPI_SCALE: f32 = 8.0;

pub(crate) fn sanitize_dpi_scale(dpi_scale: f32) -> f32 {
    if !dpi_scale.is_finite() {
        1.0
    } else {
        dpi_scale.clamp(MIN_DPI_SCALE, MAX_DPI_SCALE)
    }
}

pub(crate) fn validate_dimensions(width: i32, height: i32) -> Result<(u32, u32), String> {
    if width <= 0 || height <= 0 {
        return Err(format!("invalid dimensions: {}x{}", width, height));
    }
    let w = width as u32;
    let h = height as u32;
    if w > MAX_DIM_PX || h > MAX_DIM_PX {
        return Err(format!(
            "dimensions exceed maximum {}x{}: {}x{}",
            MAX_DIM_PX, MAX_DIM_PX, w, h
        ));
    }
    let pixels = (w as u64)
        .checked_mul(h as u64)
        .ok_or_else(|| format!("pixel count overflow: {}x{}", w, h))?;
    if pixels > MAX_PIXELS {
        return Err(format!(
            "pixel count {} exceeds maximum {} ({}x{})",
            pixels, MAX_PIXELS, w, h
        ));
    }
    Ok((w, h))
}

pub(crate) fn checked_rgba_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_DIM_PX || height > MAX_DIM_PX {
        return None;
    }
    let pixels = (width as u64).checked_mul(height as u64)?;
    if pixels > MAX_PIXELS {
        return None;
    }
    let bytes = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if bytes > i32::MAX as usize {
        return None;
    }
    Some(bytes)
}

pub fn validate_surface_dimensions(width: i32, height: i32) -> Result<(u32, u32), String> {
    validate_dimensions(width, height)
}

pub fn checked_surface_rgba_len(width: u32, height: u32) -> Option<usize> {
    checked_rgba_len(width, height)
}

pub(crate) enum EngineCommand {
    Resize {
        width: i32,
        height: i32,
        dpi_scale: f32,
    },
    SetPaused(bool),
    SetLowMode(bool),
    PostJson(String),
    Mouse {
        kind: i32,
        css_x: f32,
        css_y: f32,
    },
    Key {
        kind: i32,
        vk: i32,
        text: String,
    },
}

pub(crate) fn target_frame_duration(paused: bool, low_mode: bool, transitioning: bool) -> Duration {
    if paused {
        Duration::from_millis(120)
    } else if transitioning {
        Duration::from_millis(16)
    } else if low_mode {
        Duration::from_millis(66)
    } else {
        Duration::from_millis(33)
    }
}

pub(crate) fn advance_frame_deadline(
    prev_deadline: Instant,
    frame_start: Instant,
    now: Instant,
    interval: Duration,
) -> Instant {
    let cand = prev_deadline + interval;
    if cand > now {
        cand
    } else {
        let from_start = frame_start + interval;
        if from_start > now {
            from_start
        } else {
            now
        }
    }
}

pub(crate) fn apply_engine_command(st: &mut AppState, cmd: EngineCommand) -> bool {
    match cmd {
        EngineCommand::Resize {
            width,
            height,
            dpi_scale,
        } => {
            let Ok((w, h)) = validate_dimensions(width, height) else {
                return false;
            };
            st.width_px = (w as i32).max(MIN_DIM_PX);
            st.height_px = (h as i32).max(MIN_DIM_PX);
            st.dpi_scale = sanitize_dpi_scale(dpi_scale);
            st.recompute_layout();
            true
        }
        EngineCommand::SetPaused(p) => {
            let waking = st.paused && !p;
            st.paused = p;
            waking
        }
        EngineCommand::SetLowMode(low) => {
            apply_low_mode_to_state(st, low);
            false
        }
        EngineCommand::PostJson(text) => {
            st.handle_json(&text);
            false
        }
        EngineCommand::Mouse { kind, css_x, css_y } => {
            st.handle_mouse(kind, css_x, css_y);
            kind == 1 || kind == 2
        }
        EngineCommand::Key { kind, vk, text } => {
            st.handle_key(kind, vk, &text);
            true
        }
    }
}

pub(crate) fn drain_state_outbox(st: &mut AppState, shared: &Mutex<VecDeque<String>>) {
    if st.outbox.is_empty() {
        return;
    }
    let Ok(mut q) = shared.lock() else {
        return;
    };
    while let Some(ev) = st.outbox.pop_front() {
        if ev.contains("\"t\":\"moveIcons\"") {
            q.retain(|m| !m.contains("\"t\":\"moveIcons\""));
        }
        while q.len() >= ENGINE_OUTBOX_CAP {
            q.pop_front();
        }
        q.push_back(ev);
    }
}

pub(crate) struct InboxBatch {
    pub shutdown: bool,
    pub resize: Option<(i32, i32, f32)>,
    pub paused: Option<bool>,
    pub low_mode: Option<bool>,
    pub mouse_move: Option<(f32, f32)>,
    pub reliable: Vec<EngineCommand>,
}

#[derive(Default)]
pub(crate) struct EngineInbox {
    shutdown: bool,
    pending_resize: Option<(i32, i32, f32)>,
    pending_paused: Option<bool>,
    pending_low_mode: Option<bool>,
    pending_mouse_move: Option<(f32, f32)>,
    reliable: VecDeque<EngineCommand>,
}

fn is_ephemeral_json(cmd: &EngineCommand) -> bool {
    match cmd {
        EngineCommand::PostJson(text) => {
            text.contains("\"t\":\"icons\"")
                || text.contains("\"t\":\"windows\"")
                || text.contains("\"t\":\"audio\"")
        }
        _ => false,
    }
}

impl EngineInbox {
    pub(crate) fn has_pending(&self) -> bool {
        self.shutdown
            || self.pending_resize.is_some()
            || self.pending_paused.is_some()
            || self.pending_low_mode.is_some()
            || self.pending_mouse_move.is_some()
            || !self.reliable.is_empty()
    }

    pub(crate) fn set_resize(&mut self, width: i32, height: i32, dpi_scale: f32) {
        self.pending_resize = Some((width, height, dpi_scale));
    }

    pub(crate) fn set_paused(&mut self, paused: bool) {
        self.pending_paused = Some(paused);
    }

    pub(crate) fn set_low_mode(&mut self, low: bool) {
        self.pending_low_mode = Some(low);
    }

    pub(crate) fn set_mouse_move(&mut self, css_x: f32, css_y: f32) {
        self.pending_mouse_move = Some((css_x, css_y));
    }

    pub(crate) fn request_shutdown(&mut self) {
        self.shutdown = true;
    }

    pub(crate) fn push_reliable(&mut self, cmd: EngineCommand) -> bool {
        if self.reliable.len() >= ENGINE_CMD_QUEUE_CAP {
            if let Some(pos) = self.reliable.iter().position(is_ephemeral_json) {
                self.reliable.remove(pos);
            } else {
                eprintln!("DiyarDeskGl: reliable command queue full ({ENGINE_CMD_QUEUE_CAP}); dropping command");
                return false;
            }
        }
        self.reliable.push_back(cmd);
        true
    }

    pub(crate) fn take_batch(&mut self) -> InboxBatch {
        InboxBatch {
            shutdown: self.shutdown,
            resize: self.pending_resize.take(),
            paused: self.pending_paused.take(),
            low_mode: self.pending_low_mode.take(),
            mouse_move: self.pending_mouse_move.take(),
            reliable: self.reliable.drain(..).collect(),
        }
    }
}

pub(crate) fn apply_inbox_batch(st: &mut AppState, batch: InboxBatch) -> (bool, bool) {
    if batch.shutdown {
        return (false, true);
    }
    let mut wake = false;
    if let Some((width, height, dpi_scale)) = batch.resize {
        wake |= apply_engine_command(
            st,
            EngineCommand::Resize {
                width,
                height,
                dpi_scale,
            },
        );
    }
    if let Some(p) = batch.paused {
        wake |= apply_engine_command(st, EngineCommand::SetPaused(p));
    }
    if let Some(low) = batch.low_mode {
        wake |= apply_engine_command(st, EngineCommand::SetLowMode(low));
    }
    for cmd in batch.reliable {
        wake |= apply_engine_command(st, cmd);
    }
    if let Some((css_x, css_y)) = batch.mouse_move {
        wake |= apply_engine_command(
            st,
            EngineCommand::Mouse {
                kind: 0,
                css_x,
                css_y,
            },
        );
    }
    (wake, false)
}

#[cfg(target_os = "windows")]
pub struct GlEngine {
    pub(crate) inbox: Arc<(Mutex<EngineInbox>, Condvar)>,
    pub(crate) outbox: Arc<Mutex<VecDeque<String>>>,
    pub(crate) plugin_frame: Arc<PluginFrameSlot>,
    pub(crate) stop_flag: Arc<AtomicBool>,
    pub(crate) worker: Option<JoinHandle<()>>,
}

#[cfg(target_os = "windows")]
impl GlEngine {
    pub(crate) fn update_inbox<F: FnOnce(&mut EngineInbox)>(&self, f: F) {
        let (lock, cvar) = &*self.inbox;
        if let Ok(mut guard) = lock.lock() {
            f(&mut guard);
            cvar.notify_one();
        }
    }
}

pub struct GlEmbeddedEngine {
    pub(crate) gl: GlFns,
    pub(crate) renderer: Renderer,
    pub(crate) state: AppState,
    pub(crate) plugin_frame: Arc<PluginFrameSlot>,
    pub(crate) destroyed_gl: bool,
}

pub(crate) unsafe fn create_embedded_engine_checked(
    width: i32,
    height: i32,
    dpi_scale: f32,
) -> Result<*mut GlEmbeddedEngine, String> {
    let (w, h) = validate_dimensions(width, height)?;
    let width = (w as i32).max(MIN_DIM_PX);
    let height = (h as i32).max(MIN_DIM_PX);
    let dpi_scale = sanitize_dpi_scale(dpi_scale);
    let gl = GlFns::load()?;
    let renderer = Renderer::new(&gl)?;
    let state = AppState::new(width, height, dpi_scale);
    let plugin_frame = Arc::new(PluginFrameSlot::new());
    Ok(Box::into_raw(Box::new(GlEmbeddedEngine {
        gl,
        renderer,
        state,
        plugin_frame,
        destroyed_gl: false,
    })))
}

#[cfg(not(target_os = "windows"))]
pub(crate) struct HeadlessInner {
    pub(crate) ctx: EglHeadlessContext,
    pub(crate) gl: GlFns,
    pub(crate) renderer: Renderer,
    pub(crate) state: AppState,
    pub(crate) fbo: gl::GLuint,
    pub(crate) color_tex: gl::GLuint,
    pub(crate) depth_rb: gl::GLuint,
    pub(crate) fbo_w: i32,
    pub(crate) fbo_h: i32,
    pub(crate) scratch: Vec<u8>,
}

#[cfg(not(target_os = "windows"))]
impl HeadlessInner {
    pub(crate) unsafe fn ensure_fbo(&mut self, w: i32, h: i32) -> bool {
        let Ok((wu, hu)) = validate_dimensions(w, h) else {
            return false;
        };
        let w = (wu as i32).max(MIN_DIM_PX);
        let h = (hu as i32).max(MIN_DIM_PX);
        if self.fbo != 0 && self.fbo_w == w && self.fbo_h == h {
            return true;
        }
        self.destroy_fbo();

        let mut fbo = 0;
        let mut tex = 0;
        let mut depth_rb = 0;
        (self.gl.GenFramebuffers)(1, &mut fbo);
        (self.gl.GenTextures)(1, &mut tex);
        (self.gl.BindTexture)(gl::GL_TEXTURE_2D, tex);
        (self.gl.TexImage2D)(
            gl::GL_TEXTURE_2D,
            0,
            gl::GL_RGBA8 as gl::GLint,
            w,
            h,
            0,
            gl::GL_RGBA,
            gl::GL_UNSIGNED_BYTE,
            std::ptr::null(),
        );
        (self.gl.TexParameteri)(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_MIN_FILTER, gl::GL_LINEAR);
        (self.gl.TexParameteri)(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_MAG_FILTER, gl::GL_LINEAR);
        (self.gl.TexParameteri)(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_WRAP_S, gl::GL_CLAMP_TO_EDGE);
        (self.gl.TexParameteri)(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_WRAP_T, gl::GL_CLAMP_TO_EDGE);

        (self.gl.GenRenderbuffers)(1, &mut depth_rb);
        (self.gl.BindRenderbuffer)(gl::GL_RENDERBUFFER, depth_rb);
        (self.gl.RenderbufferStorage)(gl::GL_RENDERBUFFER, gl::GL_DEPTH_COMPONENT24, w, h);

        let _zero = DefaultFboGuard::new(0);
        (self.gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, fbo);
        (self.gl.FramebufferTexture2D)(
            gl::GL_FRAMEBUFFER,
            gl::GL_COLOR_ATTACHMENT0,
            gl::GL_TEXTURE_2D,
            tex,
            0,
        );
        (self.gl.FramebufferRenderbuffer)(
            gl::GL_FRAMEBUFFER,
            gl::GL_DEPTH_ATTACHMENT,
            gl::GL_RENDERBUFFER,
            depth_rb,
        );
        let status = (self.gl.CheckFramebufferStatus)(gl::GL_FRAMEBUFFER);
        (self.gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, 0);

        if status != gl::GL_FRAMEBUFFER_COMPLETE {
            (self.gl.DeleteRenderbuffers)(1, &depth_rb);
            (self.gl.DeleteTextures)(1, &tex);
            (self.gl.DeleteFramebuffers)(1, &fbo);
            return false;
        }
        self.fbo = fbo;
        self.color_tex = tex;
        self.depth_rb = depth_rb;
        self.fbo_w = w;
        self.fbo_h = h;
        true
    }

    pub(crate) unsafe fn destroy_fbo(&mut self) {
        if self.depth_rb != 0 {
            (self.gl.DeleteRenderbuffers)(1, &self.depth_rb);
            self.depth_rb = 0;
        }
        if self.color_tex != 0 {
            (self.gl.DeleteTextures)(1, &self.color_tex);
            self.color_tex = 0;
        }
        if self.fbo != 0 {
            (self.gl.DeleteFramebuffers)(1, &self.fbo);
            self.fbo = 0;
        }
        self.fbo_w = 0;
        self.fbo_h = 0;
    }

    pub(crate) unsafe fn render_to_scratch(&mut self, dt: f32) -> Option<(usize, usize)> {
        if !self.ctx.make_current() {
            return None;
        }
        let w = self.state.width_px.max(64);
        let h = self.state.height_px.max(64);
        if !self.ensure_fbo(w, h) {
            self.ctx.release_current();
            return None;
        }
        if !self.state.paused && dt > 0.0 {
            self.state.step(dt.clamp(0.0, 0.08));
        }
        let _guard = DefaultFboGuard::new(self.fbo);
        (self.gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, 0);
        self.renderer.render(&self.gl, &mut self.state);
        (self.gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, 0);
        (self.gl.Finish)();

        let Some(needed) = checked_rgba_len(w as u32, h as u32) else {
            drop(_guard);
            self.ctx.release_current();
            return None;
        };
        if self.scratch.len() != needed {
            self.scratch.resize(needed, 0);
        }
        (self.gl.ReadPixels)(
            0,
            0,
            w,
            h,
            gl::GL_RGBA,
            gl::GL_UNSIGNED_BYTE,
            self.scratch.as_mut_ptr() as *mut c_void,
        );
        drop(_guard);
        self.ctx.release_current();
        Some((w as usize, h as usize))
    }
}

#[cfg(not(target_os = "windows"))]
pub struct GlHeadlessEngine {
    pub(crate) inner: Mutex<HeadlessInner>,
}
