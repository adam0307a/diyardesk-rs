use crate::custom_plugin::{self, PluginFrameSlot};
use crate::engine::*;
#[cfg(not(target_os = "windows"))]
use crate::gl::EglHeadlessContext;
use crate::gl::{self, DefaultFboGuard, GlFns};
#[cfg(target_os = "windows")]
use crate::gl::WglContext;
use crate::renderer::Renderer;
use crate::state::AppState;
use crate::theme_registry;
use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
#[cfg(target_os = "windows")]
use std::sync::mpsc;
#[cfg(target_os = "windows")]
use std::thread;
use std::time::{Duration, Instant};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::HWND;

#[no_mangle]
pub unsafe extern "C" fn ddgl_is_native_theme(theme_id: *const c_char) -> i32 {
    if theme_id.is_null() {
        return 0;
    }
    let Ok(id) = CStr::from_ptr(theme_id).to_str() else {
        return 0;
    };
    if theme_registry::is_native_theme_id(id) {
        1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_set_in_process_plugins_allowed(allowed: i32) {
    custom_plugin::set_in_process_plugins_allowed(allowed != 0);
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_create(
    hwnd: isize,
    width: i32,
    height: i32,
    dpi_scale: f32,
) -> *mut GlEngine {
    if hwnd == 0 {
        return std::ptr::null_mut();
    }
    let Ok((w, h)) = validate_dimensions(width, height) else {
        return std::ptr::null_mut();
    };
    let width = (w as i32).max(MIN_DIM_PX);
    let height = (h as i32).max(MIN_DIM_PX);
    let dpi_scale = sanitize_dpi_scale(dpi_scale);
    let inbox = Arc::new((Mutex::new(EngineInbox::default()), Condvar::new()));
    let outbox = Arc::new(Mutex::new(VecDeque::new()));
    let plugin_frame = Arc::new(PluginFrameSlot::new());
    let stop_flag = Arc::new(AtomicBool::new(false));

    let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
    let inbox_bg = Arc::clone(&inbox);
    let outbox_bg = Arc::clone(&outbox);
    let plugin_frame_bg = Arc::clone(&plugin_frame);
    let stop_bg = Arc::clone(&stop_flag);

    let worker = thread::spawn(move || {
        let hwnd_ptr = hwnd as HWND;
        let ctx = match WglContext::create(hwnd_ptr) {
            Ok(c) => c,
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };
        let gl = match GlFns::load() {
            Ok(g) => g,
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };
        let mut renderer = match Renderer::new(&gl) {
            Ok(r) => r,
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };
        let mut state = AppState::new(width, height, dpi_scale);
        state.plugin_frame = Some(plugin_frame_bg);

        let _ = init_tx.send(Ok(()));

        let mut last_step = Instant::now();
        let mut next_frame = Instant::now();
        while !stop_bg.load(Ordering::Relaxed) {
            loop {
                if stop_bg.load(Ordering::Relaxed) {
                    break;
                }
                let batch = {
                    let (lock, cvar) = &*inbox_bg;
                    let Ok(mut guard) = lock.lock() else {
                        stop_bg.store(true, Ordering::Relaxed);
                        break;
                    };
                    let now = Instant::now();
                    if now >= next_frame {
                        if guard.has_pending() {
                            Some(guard.take_batch())
                        } else {
                            None
                        }
                    } else if !guard.has_pending() {
                        let wait = next_frame.saturating_duration_since(now);
                        let (g, _) = match cvar.wait_timeout(guard, wait) {
                            Ok(res) => res,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        guard = g;
                        if guard.has_pending() {
                            Some(guard.take_batch())
                        } else {
                            None
                        }
                    } else {
                        Some(guard.take_batch())
                    }
                };

                if let Some(b) = batch {
                    let (wake, should_stop) = apply_inbox_batch(&mut state, b);
                    drain_state_outbox(&mut state, &outbox_bg);
                    if should_stop {
                        stop_bg.store(true, Ordering::Relaxed);
                        break;
                    }
                    if wake && !state.paused {
                        next_frame = Instant::now();
                        break;
                    }
                }
                if Instant::now() >= next_frame {
                    break;
                }
            }

            if stop_bg.load(Ordering::Relaxed) {
                break;
            }

            let extra_batch = {
                let (lock, _) = &*inbox_bg;
                lock.lock()
                    .ok()
                    .filter(|g| g.has_pending())
                    .map(|mut g| g.take_batch())
            };
            if let Some(b) = extra_batch {
                let (_, should_stop) = apply_inbox_batch(&mut state, b);
                if should_stop {
                    stop_bg.store(true, Ordering::Relaxed);
                    break;
                }
            }

            let frame_start = Instant::now();
            let dt = frame_start.duration_since(last_step).as_secs_f32().min(0.08);
            last_step = frame_start;
            if !state.paused {
                state.step(dt);
                if ctx.make_current() {
                    renderer.render(&gl, &mut state);
                    ctx.swap();
                }
            }
            drain_state_outbox(&mut state, &outbox_bg);

            let interval = target_frame_duration(
                state.paused,
                state.low_mode,
                state.transition_active,
            );
            next_frame = advance_frame_deadline(next_frame, frame_start, Instant::now(), interval);
        }

        if ctx.make_current() {
            renderer.destroy(&gl);
        }
    });

    match init_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Box::into_raw(Box::new(GlEngine {
            inbox,
            outbox,
            plugin_frame,
            stop_flag,
            worker: Some(worker),
        })),
        _ => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = worker.join();
            std::ptr::null_mut()
        }
    }
}

#[cfg(target_os = "windows")]
pub unsafe fn ddgl_plugin_frame_slot(engine: *mut GlEngine) -> Option<Arc<PluginFrameSlot>> {
    if engine.is_null() {
        None
    } else {
        Some(Arc::clone(&(&*engine).plugin_frame))
    }
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_destroy(engine: *mut GlEngine) {
    if engine.is_null() {
        return;
    }
    let mut eng = Box::from_raw(engine);
    eng.stop_flag.store(true, Ordering::Release);
    eng.update_inbox(|q| q.request_shutdown());
    if let Some(h) = eng.worker.take() {
        let _ = h.join();
    }
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_resize(engine: *mut GlEngine, width: i32, height: i32, dpi_scale: f32) {
    if engine.is_null() { return; }
    (&*engine).update_inbox(|q| q.set_resize(width, height, dpi_scale));
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_set_paused(engine: *mut GlEngine, paused: i32) {
    if engine.is_null() { return; }
    (&*engine).update_inbox(|q| q.set_paused(paused != 0));
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_set_low_mode(engine: *mut GlEngine, low: i32) {
    if engine.is_null() { return; }
    (&*engine).update_inbox(|q| q.set_low_mode(low != 0));
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_post_json(engine: *mut GlEngine, utf8_ptr: *const c_char) {
    if engine.is_null() || utf8_ptr.is_null() { return; }
    let Ok(text) = CStr::from_ptr(utf8_ptr).to_str() else { return };
    (&*engine).update_inbox(|q| {
        q.push_reliable(EngineCommand::PostJson(text.to_string()));
    });
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_mouse(engine: *mut GlEngine, kind: i32, css_x: f32, css_y: f32) -> i32 {
    if engine.is_null() { return 0; }
    let eng = &*engine;
    let (lock, cvar) = &*eng.inbox;
    let Ok(mut guard) = lock.lock() else { return 0 };
    let ok = if kind == 0 {
        guard.set_mouse_move(css_x, css_y);
        true
    } else {
        guard.push_reliable(EngineCommand::Mouse { kind, css_x, css_y })
    };
    cvar.notify_one();
    if ok { 1 } else { 0 }
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_key(engine: *mut GlEngine, kind: i32, vk: i32, utf8_ptr: *const c_char) {
    if engine.is_null() { return; }
    let text = if utf8_ptr.is_null() {
        ""
    } else {
        CStr::from_ptr(utf8_ptr).to_str().unwrap_or("")
    };
    (&*engine).update_inbox(|q| {
        q.push_reliable(EngineCommand::Key {
            kind,
            vk,
            text: text.to_string(),
        });
    });
}

#[cfg(target_os = "windows")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_poll_event(
    engine: *mut GlEngine,
    buf: *mut c_char,
    buf_len: i32,
) -> i32 {
    if engine.is_null() || buf.is_null() || buf_len <= 1 { return 0; }
    let eng = &*engine;
    let msg = {
        let Ok(mut q) = eng.outbox.lock() else { return 0 };
        q.pop_front()
    };
    let Some(s) = msg else { return 0 };
    let bytes = s.as_bytes();
    let copy_len = bytes.len().min((buf_len - 1) as usize);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, copy_len);
    *buf.add(copy_len) = 0;
    copy_len as i32
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_create(
    width: i32,
    height: i32,
    dpi_scale: f32,
) -> *mut GlEmbeddedEngine {
    create_embedded_engine_checked(width, height, dpi_scale).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_destroy(engine: *mut GlEmbeddedEngine) {
    if engine.is_null() {
        return;
    }
    let mut eng = Box::from_raw(engine);
    if !eng.destroyed_gl {
        eng.renderer.destroy(&eng.gl);
        eng.destroyed_gl = true;
    }
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_resize(
    engine: *mut GlEmbeddedEngine,
    width: i32,
    height: i32,
    dpi_scale: f32,
) {
    if engine.is_null() {
        return;
    }
    let Ok((w, h)) = validate_dimensions(width, height) else {
        return;
    };
    let eng = &mut *engine;
    eng.state.width_px = (w as i32).max(MIN_DIM_PX);
    eng.state.height_px = (h as i32).max(MIN_DIM_PX);
    eng.state.dpi_scale = sanitize_dpi_scale(dpi_scale);
    eng.state.recompute_layout();
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_set_paused(engine: *mut GlEmbeddedEngine, paused: i32) {
    if engine.is_null() {
        return;
    }
    (&mut *engine).state.paused = paused != 0;
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_set_low_mode(engine: *mut GlEmbeddedEngine, low: i32) {
    if engine.is_null() {
        return;
    }
    apply_low_mode_to_state(&mut (&mut *engine).state, low != 0);
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_post_json(
    engine: *mut GlEmbeddedEngine,
    utf8_ptr: *const c_char,
) {
    if engine.is_null() || utf8_ptr.is_null() {
        return;
    }
    let Ok(text) = CStr::from_ptr(utf8_ptr).to_str() else {
        return;
    };
    (&mut *engine).state.handle_json(text);
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_mouse(
    engine: *mut GlEmbeddedEngine,
    kind: i32,
    css_x: f32,
    css_y: f32,
) -> i32 {
    if engine.is_null() {
        return 0;
    }
    if (&mut *engine).state.handle_mouse(kind, css_x, css_y) {
        1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_key(
    engine: *mut GlEmbeddedEngine,
    kind: i32,
    vk: i32,
    utf8_ptr: *const c_char,
) {
    if engine.is_null() {
        return;
    }
    let text = if utf8_ptr.is_null() {
        ""
    } else {
        CStr::from_ptr(utf8_ptr).to_str().unwrap_or("")
    };
    (&mut *engine).state.handle_key(kind, vk, text);
}

#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_poll_event(
    engine: *mut GlEmbeddedEngine,
    buf: *mut c_char,
    buf_len: i32,
) -> i32 {
    if engine.is_null() || buf.is_null() || buf_len <= 1 {
        return 0;
    }
    let Some(s) = (&mut *engine).state.outbox.pop_front() else {
        return 0;
    };
    let bytes = s.as_bytes();
    let copy_len = bytes.len().min((buf_len - 1) as usize);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, copy_len);
    *buf.add(copy_len) = 0;
    copy_len as i32
}

/// Renders one frame into `target_fbo` (pass `u32::MAX` to auto-detect the currently bound FBO).
/// Steps simulation by `dt` seconds when not paused and `dt > 0`.
#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_render(
    engine: *mut GlEmbeddedEngine,
    dt: f32,
    target_fbo: u32,
) -> i32 {
    if engine.is_null() {
        return 0;
    }
    let eng = &mut *engine;
    let resolved_fbo = if target_fbo == u32::MAX {
        let mut cur: gl::GLint = 0;
        (eng.gl.GetIntegerv)(gl::GL_FRAMEBUFFER_BINDING, &mut cur);
        cur.max(0) as gl::GLuint
    } else {
        target_fbo
    };

    if !eng.state.paused && dt > 0.0 {
        eng.state.step(dt.clamp(0.0, 0.08));
    }

    let _guard = DefaultFboGuard::new(resolved_fbo);
    (eng.gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, 0);
    // Reset host-inherited GL state (e.g. Gtk.GLArea enables GL_DEPTH_TEST when a
    // depth buffer is attached, which would discard 2D themes that don't toggle depth).
    (eng.gl.Disable)(gl::GL_DEPTH_TEST);
    (eng.gl.Disable)(gl::GL_SCISSOR_TEST);
    (eng.gl.Disable)(gl::GL_CULL_FACE);
    (eng.gl.Disable)(gl::GL_BLEND);
    (eng.gl.DepthMask)(gl::GL_TRUE);
    eng.renderer.render(&eng.gl, &mut eng.state);
    drop(_guard);
    restore_host_gl_state(&eng.gl, resolved_fbo);
    1
}

/// Reads top-down RGBA8 pixels from `target_fbo` (`u32::MAX` = currently bound FBO).
/// Returns number of bytes written (`w * h * 4`), or 0 on error.
#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_read_rgba(
    engine: *mut GlEmbeddedEngine,
    target_fbo: u32,
    out_rgba: *mut u8,
    buf_len: i32,
) -> i32 {
    if engine.is_null() || out_rgba.is_null() || buf_len <= 0 {
        return 0;
    }
    let eng = &mut *engine;
    let Ok((w_u32, h_u32)) = validate_dimensions(eng.state.width_px, eng.state.height_px) else {
        return 0;
    };
    let Some(needed) = checked_rgba_len(w_u32, h_u32) else {
        return 0;
    };
    let w = w_u32 as usize;
    let h = h_u32 as usize;
    if (buf_len as usize) < needed {
        return 0;
    }
    let resolved_fbo = if target_fbo == u32::MAX {
        let mut cur: gl::GLint = 0;
        (eng.gl.GetIntegerv)(gl::GL_FRAMEBUFFER_BINDING, &mut cur);
        cur.max(0) as gl::GLuint
    } else {
        target_fbo
    };
    let _guard = DefaultFboGuard::new(resolved_fbo);
    (eng.gl.BindFramebuffer)(gl::GL_FRAMEBUFFER, 0);
    (eng.gl.Finish)();
    let mut raw = vec![0u8; needed];
    (eng.gl.ReadPixels)(
        0,
        0,
        w as gl::GLsizei,
        h as gl::GLsizei,
        gl::GL_RGBA,
        gl::GL_UNSIGNED_BYTE,
        raw.as_mut_ptr() as *mut c_void,
    );
    drop(_guard);
    let dst = std::slice::from_raw_parts_mut(out_rgba, needed);
    flip_rgba_vertical(&raw, dst, w, h);
    needed as i32
}

/// Captures the current `target_fbo` (`u32::MAX` = currently bound FBO) and writes a PNG file.
/// Returns 1 on success, 0 on failure.
#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_render_png(
    engine: *mut GlEmbeddedEngine,
    target_fbo: u32,
    out_path: *const c_char,
) -> i32 {
    if engine.is_null() || out_path.is_null() {
        return 0;
    }
    let Ok(path) = CStr::from_ptr(out_path).to_str() else {
        return 0;
    };
    let eng = &mut *engine;
    let Ok((w, h)) = validate_dimensions(eng.state.width_px, eng.state.height_px) else {
        return 0;
    };
    let Some(needed) = checked_rgba_len(w, h) else {
        return 0;
    };
    let mut rgba = vec![0u8; needed];
    let n = ddgl_embedded_read_rgba(engine, target_fbo, rgba.as_mut_ptr(), needed as i32);
    if n <= 0 {
        return 0;
    }
    if image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).is_ok() {
        1
    } else {
        0
    }
}

/// Submits an RGBA8 frame from an out-of-process `PluginHost` into the embedded engine.
/// Attaches the isolated frame slot on first use so hosts that run plugins out-of-process
/// never fall back to in-process `dlopen`.
/// Returns 1 on success, 0 on invalid arguments or bounds violation.
#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_submit_plugin_frame(
    engine: *mut GlEmbeddedEngine,
    width: i32,
    height: i32,
    rgba_ptr: *const u8,
    rgba_len: usize,
) -> i32 {
    if engine.is_null() || rgba_ptr.is_null() {
        return 0;
    }
    let Ok((w, h)) = validate_dimensions(width, height) else {
        return 0;
    };
    let Some(expected) = checked_rgba_len(w, h) else {
        return 0;
    };
    if rgba_len != expected {
        return 0;
    }
    let eng = &mut *engine;
    let slice = std::slice::from_raw_parts(rgba_ptr, expected);
    if eng.plugin_frame.submit(w, h, slice.to_vec()).is_ok() {
        eng.state.plugin_frame = Some(Arc::clone(&eng.plugin_frame));
        1
    } else {
        0
    }
}

/// Clears any staged out-of-process plugin frame on the embedded engine.
#[no_mangle]
pub unsafe extern "C" fn ddgl_embedded_clear_plugin_frame(engine: *mut GlEmbeddedEngine) {
    if engine.is_null() {
        return;
    }
    let eng = &mut *engine;
    eng.plugin_frame.clear();
    eng.state.plugin_frame = None;
}

#[cfg(target_os = "linux")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_plugin_session_create(
    theme_dir_utf8: *const c_char,
    entry_utf8: *const c_char,
    width: i32,
    height: i32,
    dpr: f32,
) -> *mut custom_plugin::StandalonePluginSession {
    if theme_dir_utf8.is_null() || entry_utf8.is_null() {
        return std::ptr::null_mut();
    }
    let (Ok(dir_s), Ok(entry_s)) = (
        CStr::from_ptr(theme_dir_utf8).to_str(),
        CStr::from_ptr(entry_utf8).to_str(),
    ) else {
        return std::ptr::null_mut();
    };
    match custom_plugin::StandalonePluginSession::new(
        std::path::Path::new(dir_s),
        entry_s,
        width,
        height,
        dpr,
    ) {
        Ok(sess) => Box::into_raw(Box::new(sess)),
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(target_os = "linux")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_plugin_session_resize(
    session: *mut custom_plugin::StandalonePluginSession,
    width: i32,
    height: i32,
    dpr: f32,
) -> i32 {
    if session.is_null() {
        return 0;
    }
    if (&mut *session).resize(width, height, dpr).is_ok() {
        1
    } else {
        0
    }
}

#[cfg(target_os = "linux")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_plugin_session_post_json(
    session: *mut custom_plugin::StandalonePluginSession,
    json_utf8: *const c_char,
) {
    if session.is_null() || json_utf8.is_null() {
        return;
    }
    if let Ok(msg) = CStr::from_ptr(json_utf8).to_str() {
        (&*session).post_json(msg);
    }
}

#[cfg(target_os = "linux")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_plugin_session_render_rgba(
    session: *mut custom_plugin::StandalonePluginSession,
    dt: f32,
    out_rgba: *mut u8,
    buf_len: usize,
) -> i32 {
    if session.is_null() || out_rgba.is_null() {
        return 0;
    }
    let sess = &mut *session;
    let (w, h) = sess.size();
    let Some(expected) = checked_rgba_len(w, h) else {
        return 0;
    };
    if buf_len < expected {
        return 0;
    }
    let dst = std::slice::from_raw_parts_mut(out_rgba, expected);
    if sess.render_rgba(dt, dst).is_ok() {
        expected as i32
    } else {
        0
    }
}

#[cfg(target_os = "linux")]
#[no_mangle]
pub unsafe extern "C" fn ddgl_plugin_session_destroy(
    session: *mut custom_plugin::StandalonePluginSession,
) {
    if !session.is_null() {
        drop(Box::from_raw(session));
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_create(
    width: i32,
    height: i32,
    dpi_scale: f32,
) -> *mut GlHeadlessEngine {
    let Ok((w, h)) = validate_dimensions(width, height) else {
        return std::ptr::null_mut();
    };
    let width = (w as i32).max(MIN_DIM_PX);
    let height = (h as i32).max(MIN_DIM_PX);
    let dpi_scale = sanitize_dpi_scale(dpi_scale);
    let ctx = match EglHeadlessContext::create() {
        Ok(c) => c,
        Err(_) => return std::ptr::null_mut(),
    };
    if !ctx.make_current() {
        return std::ptr::null_mut();
    }
    let gl = match GlFns::load() {
        Ok(g) => g,
        Err(_) => {
            ctx.release_current();
            return std::ptr::null_mut();
        }
    };
    let renderer = match Renderer::new(&gl) {
        Ok(r) => r,
        Err(_) => {
            ctx.release_current();
            return std::ptr::null_mut();
        }
    };
    let mut state = AppState::new(width, height, dpi_scale);
    state.sync_bake = true;
    let mut inner = HeadlessInner {
        ctx,
        gl,
        renderer,
        state,
        fbo: 0,
        color_tex: 0,
        depth_rb: 0,
        fbo_w: 0,
        fbo_h: 0,
        scratch: Vec::new(),
    };
    let ok = inner.ensure_fbo(width, height);
    inner.ctx.release_current();
    if !ok {
        if inner.ctx.make_current() {
            inner.destroy_fbo();
            inner.renderer.destroy(&inner.gl);
            inner.ctx.release_current();
        }
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(GlHeadlessEngine {
        inner: Mutex::new(inner),
    }))
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_destroy(engine: *mut GlHeadlessEngine) {
    if engine.is_null() {
        return;
    }
    let eng = Box::from_raw(engine);
    if let Ok(mut inner) = eng.inner.into_inner() {
        if inner.ctx.make_current() {
            inner.destroy_fbo();
            let HeadlessInner { ref gl, ref mut renderer, ref ctx, .. } = inner;
            renderer.destroy(gl);
            ctx.release_current();
        }
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_resize(
    engine: *mut GlHeadlessEngine,
    width: i32,
    height: i32,
    dpi_scale: f32,
) {
    if engine.is_null() {
        return;
    }
    if let Ok(mut inner) = (&*engine).inner.lock() {
        let Ok((w, h)) = validate_dimensions(width, height) else {
            return;
        };
        inner.state.width_px = (w as i32).max(MIN_DIM_PX);
        inner.state.height_px = (h as i32).max(MIN_DIM_PX);
        inner.state.dpi_scale = sanitize_dpi_scale(dpi_scale);
        inner.state.recompute_layout();
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_set_paused(engine: *mut GlHeadlessEngine, paused: i32) {
    if engine.is_null() {
        return;
    }
    if let Ok(mut inner) = (&*engine).inner.lock() {
        inner.state.paused = paused != 0;
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_set_low_mode(engine: *mut GlHeadlessEngine, low: i32) {
    if engine.is_null() {
        return;
    }
    if let Ok(mut inner) = (&*engine).inner.lock() {
        apply_low_mode_to_state(&mut inner.state, low != 0);
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_post_json(
    engine: *mut GlHeadlessEngine,
    utf8_ptr: *const c_char,
) {
    if engine.is_null() || utf8_ptr.is_null() {
        return;
    }
    let Ok(text) = CStr::from_ptr(utf8_ptr).to_str() else {
        return;
    };
    if let Ok(mut inner) = (&*engine).inner.lock() {
        inner.state.handle_json(text);
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_mouse(
    engine: *mut GlHeadlessEngine,
    kind: i32,
    css_x: f32,
    css_y: f32,
) -> i32 {
    if engine.is_null() {
        return 0;
    }
    if let Ok(mut inner) = (&*engine).inner.lock() {
        return if inner.state.handle_mouse(kind, css_x, css_y) { 1 } else { 0 };
    }
    0
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_key(
    engine: *mut GlHeadlessEngine,
    kind: i32,
    vk: i32,
    utf8_ptr: *const c_char,
) {
    if engine.is_null() {
        return;
    }
    let text = if utf8_ptr.is_null() {
        ""
    } else {
        CStr::from_ptr(utf8_ptr).to_str().unwrap_or("")
    };
    if let Ok(mut inner) = (&*engine).inner.lock() {
        inner.state.handle_key(kind, vk, text);
    }
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_poll_event(
    engine: *mut GlHeadlessEngine,
    buf: *mut c_char,
    buf_len: i32,
) -> i32 {
    if engine.is_null() || buf.is_null() || buf_len <= 1 {
        return 0;
    }
    let msg = {
        let Ok(mut inner) = (&*engine).inner.lock() else {
            return 0;
        };
        inner.state.outbox.pop_front()
    };
    let Some(s) = msg else { return 0 };
    let bytes = s.as_bytes();
    let copy_len = bytes.len().min((buf_len - 1) as usize);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, copy_len);
    *buf.add(copy_len) = 0;
    copy_len as i32
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_render_rgba(
    engine: *mut GlHeadlessEngine,
    dt: f32,
    out_rgba: *mut u8,
    buf_len: i32,
) -> i32 {
    if engine.is_null() || out_rgba.is_null() || buf_len <= 0 {
        return 0;
    }
    let Ok(mut inner) = (&*engine).inner.lock() else {
        return 0;
    };
    let Some((w, h)) = inner.render_to_scratch(dt) else {
        return 0;
    };
    let Some(needed) = checked_rgba_len(w as u32, h as u32) else {
        return 0;
    };
    if (buf_len as usize) < needed {
        return 0;
    }
    let dst = std::slice::from_raw_parts_mut(out_rgba, needed);
    flip_rgba_vertical(&inner.scratch, dst, w, h);
    needed as i32
}

#[cfg(not(target_os = "windows"))]
#[no_mangle]
pub unsafe extern "C" fn ddgl_headless_render_png(
    engine: *mut GlHeadlessEngine,
    dt: f32,
    out_path: *const c_char,
) -> i32 {
    if engine.is_null() || out_path.is_null() {
        return 0;
    }
    let Ok(path) = CStr::from_ptr(out_path).to_str() else {
        return 0;
    };
    let Ok(mut inner) = (&*engine).inner.lock() else {
        return 0;
    };
    let Some((w, h)) = inner.render_to_scratch(dt) else {
        return 0;
    };
    let Some(needed) = checked_rgba_len(w as u32, h as u32) else {
        return 0;
    };
    let mut flipped = vec![0u8; needed];
    flip_rgba_vertical(&inner.scratch, &mut flipped, w, h);
    if image::save_buffer(path, &flipped, w as u32, h as u32, image::ColorType::Rgba8).is_ok() {
        1
    } else {
        0
    }
}
