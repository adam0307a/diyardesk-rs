//! Dynamic C-ABI loader for user-imported Rust + OpenGL 3.3 `cdylib` theme plugins
//! (`engine: "opengl-rust"`).
//!
//! ABI version 1 exports (implemented by external Rust `cdylib` crates):
//! - `extern "C" fn ddgl_plugin_abi_version() -> u32` (must return `1`)
//! - `extern "C" fn ddgl_plugin_create(gl_loader, width_px, height_px, dpr, assets_dir_utf8) -> *mut c_void`
//! - `extern "C" fn ddgl_plugin_render(ctx, dt)`
//! - `extern "C" fn ddgl_plugin_destroy(ctx)`
//! Optional exports:
//! - `extern "C" fn ddgl_plugin_resize(ctx, width_px, height_px, dpr)`
//! - `extern "C" fn ddgl_plugin_post_json(ctx, json_utf8)`
//!
//! On Windows, in-process plugin loading is disabled by default so untrusted `cdylib` code
//! only executes inside the isolated `--plugin-host` child process (`StandalonePluginSession`),
//! streaming RGBA8 frames back to the wallpaper renderer through `PluginFrameSlot`.

use crate::custom_glsl::{resolve_inside_dir, CustomGlSpec};
use crate::gl::*;
use crate::shaders::FULLSCREEN_VERT;
use crate::state::AppState;
use crate::{checked_rgba_len, validate_dimensions};
use std::ffi::{c_char, c_void, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const DDGL_PLUGIN_ABI_VERSION: u32 = 1;

const GL_PACK_ALIGNMENT: GLenum = 0x0D05;

/// In-process native plugin loading gate.
/// Defaults to `false` on Windows (where the host isolates `opengl-rust` plugins via
/// `--plugin-host` + restricted Low-integrity token + Job Object). Linux `NativeGlArea`
/// sets this to `false` at startup and spawns `deskland_linux.plugin_host`. macOS keeps
/// this `true` until an out-of-process CGL helper ships.
static IN_PROCESS_PLUGINS_ALLOWED: AtomicBool = AtomicBool::new(!cfg!(target_os = "windows"));

pub fn set_in_process_plugins_allowed(allowed: bool) {
    IN_PROCESS_PLUGINS_ALLOWED.store(allowed, Ordering::Release);
}

pub fn in_process_plugins_allowed() -> bool {
    IN_PROCESS_PLUGINS_ALLOWED.load(Ordering::Acquire)
}

pub struct PluginFrameData {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Lock-light single-slot mailbox for RGBA8 frames produced by an isolated `PluginHost` process.
#[derive(Default)]
pub struct PluginFrameSlot {
    inner: Mutex<(u64, Option<Arc<PluginFrameData>>)>,
}

impl PluginFrameSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn submit(&self, width: u32, height: u32, rgba: Vec<u8>) -> Result<u64, String> {
        let (w, h) = validate_dimensions(
            i32::try_from(width).map_err(|_| format!("plugin width overflow: {width}"))?,
            i32::try_from(height).map_err(|_| format!("plugin height overflow: {height}"))?,
        )?;
        let expected =
            checked_rgba_len(w, h).ok_or_else(|| format!("plugin frame too large: {w}x{h}"))?;
        if rgba.len() != expected {
            return Err(format!(
                "plugin frame byte mismatch: got {}, expected {} for {}x{}",
                rgba.len(),
                expected,
                w,
                h
            ));
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "plugin frame lock poisoned".to_string())?;
        let next_seq = guard.0.saturating_add(1).max(1);
        guard.0 = next_seq;
        guard.1 = Some(Arc::new(PluginFrameData {
            seq: next_seq,
            width: w,
            height: h,
            rgba,
        }));
        Ok(next_seq)
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.1 = None;
        }
    }

    pub fn latest(&self) -> Option<Arc<PluginFrameData>> {
        self.inner.lock().ok().and_then(|g| g.1.clone())
    }

    pub fn latest_if_newer(&self, last_seq: u64) -> Option<Arc<PluginFrameData>> {
        self.inner.lock().ok().and_then(|g| match g.1.as_ref() {
            Some(frame) if frame.seq != last_seq => Some(Arc::clone(frame)),
            _ => None,
        })
    }
}

pub type GlGetProcFn = unsafe extern "C" fn(*const c_char) -> *const c_void;
type AbiVersionFn = unsafe extern "C" fn() -> u32;
type CreateFn = unsafe extern "C" fn(GlGetProcFn, i32, i32, f32, *const c_char) -> *mut c_void;
type ResizeFn = unsafe extern "C" fn(*mut c_void, i32, i32, f32);
type PostJsonFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type RenderFn = unsafe extern "C" fn(*mut c_void, f32);
type DestroyFn = unsafe extern "C" fn(*mut c_void);

#[cfg(not(target_os = "windows"))]
mod dynlib {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::path::Path;

    const RTLD_NOW: c_int = 0x0002;
    const RTLD_LOCAL: c_int = 0x0000;

    extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
        fn dlerror() -> *const c_char;
    }

    pub struct Library(*mut c_void);

    impl Library {
        pub unsafe fn open(path: &Path) -> Result<Self, String> {
            let cpath = CString::new(path.to_string_lossy().as_bytes())
                .map_err(|_| "Invalid plugin path".to_string())?;
            let h = dlopen(cpath.as_ptr(), RTLD_NOW | RTLD_LOCAL);
            if h.is_null() {
                let err = dlerror();
                let msg = if err.is_null() {
                    "dlopen failed".to_string()
                } else {
                    std::ffi::CStr::from_ptr(err).to_string_lossy().into_owned()
                };
                return Err(msg);
            }
            Ok(Self(h))
        }

        pub unsafe fn sym(&self, name: &str) -> *mut c_void {
            let Ok(cname) = CString::new(name) else {
                return std::ptr::null_mut();
            };
            dlsym(self.0, cname.as_ptr())
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    dlclose(self.0);
                }
                self.0 = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod dynlib {
    use std::ffi::{c_void, CString};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    pub struct Library(HMODULE);

    impl Library {
        pub unsafe fn open(path: &Path) -> Result<Self, String> {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let h = LoadLibraryW(wide.as_ptr());
            if h.is_null() {
                return Err(format!("LoadLibraryW failed for {}", path.display()));
            }
            Ok(Self(h))
        }

        pub unsafe fn sym(&self, name: &str) -> *mut c_void {
            let Ok(cname) = CString::new(name) else {
                return std::ptr::null_mut();
            };
            match GetProcAddress(self.0, cname.as_ptr() as *const u8) {
                Some(f) => f as *mut c_void,
                None => std::ptr::null_mut(),
            }
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    FreeLibrary(self.0);
                }
                self.0 = std::ptr::null_mut();
            }
        }
    }
}

struct LoadedPlugin {
    _lib: dynlib::Library,
    ctx: *mut c_void,
    resize_fn: Option<ResizeFn>,
    post_json_fn: Option<PostJsonFn>,
    render_fn: RenderFn,
    destroy_fn: DestroyFn,
    last_w: i32,
    last_h: i32,
    last_dpr: f32,
}

impl LoadedPlugin {
    unsafe fn load(
        so_path: &Path,
        assets_dir: &Path,
        w: i32,
        h: i32,
        dpr: f32,
    ) -> Result<Self, String> {
        let lib = dynlib::Library::open(so_path)?;
        let abi_ptr = lib.sym("ddgl_plugin_abi_version");
        if abi_ptr.is_null() {
            return Err("Plugin missing ddgl_plugin_abi_version symbol".into());
        }
        let abi_fn: AbiVersionFn = std::mem::transmute(abi_ptr);
        let ver = abi_fn();
        if ver != DDGL_PLUGIN_ABI_VERSION {
            return Err(format!(
                "Unsupported plugin ABI version {ver} (expected {DDGL_PLUGIN_ABI_VERSION})"
            ));
        }

        let create_ptr = lib.sym("ddgl_plugin_create");
        let render_ptr = lib.sym("ddgl_plugin_render");
        let destroy_ptr = lib.sym("ddgl_plugin_destroy");
        if create_ptr.is_null() || render_ptr.is_null() || destroy_ptr.is_null() {
            return Err("Plugin missing required symbols (create/render/destroy)".into());
        }

        let create_fn: CreateFn = std::mem::transmute(create_ptr);
        let render_fn: RenderFn = std::mem::transmute(render_ptr);
        let destroy_fn: DestroyFn = std::mem::transmute(destroy_ptr);
        let resize_ptr = lib.sym("ddgl_plugin_resize");
        let resize_fn: Option<ResizeFn> = if resize_ptr.is_null() {
            None
        } else {
            Some(std::mem::transmute(resize_ptr))
        };
        let post_ptr = lib.sym("ddgl_plugin_post_json");
        let post_json_fn: Option<PostJsonFn> = if post_ptr.is_null() {
            None
        } else {
            Some(std::mem::transmute(post_ptr))
        };

        let c_assets = CString::new(assets_dir.to_string_lossy().as_bytes())
            .map_err(|_| "Invalid assets directory path".to_string())?;
        let ctx = create_fn(
            host_gl_get_proc,
            w.max(16),
            h.max(16),
            dpr.max(0.5),
            c_assets.as_ptr(),
        );
        if ctx.is_null() {
            return Err("ddgl_plugin_create returned null context".into());
        }
        Ok(Self {
            _lib: lib,
            ctx,
            resize_fn,
            post_json_fn,
            render_fn,
            destroy_fn,
            last_w: w.max(16),
            last_h: h.max(16),
            last_dpr: dpr.max(0.5),
        })
    }

    unsafe fn post_json(&self, msg: &str) {
        if let Some(f) = self.post_json_fn {
            if let Ok(cstr) = CString::new(msg) {
                f(self.ctx, cstr.as_ptr());
            }
        }
    }

    unsafe fn destroy(mut self) {
        if !self.ctx.is_null() {
            (self.destroy_fn)(self.ctx);
            self.ctx = std::ptr::null_mut();
        }
        // `_lib` drops after `ctx` is destroyed so plugin code is still mapped during destroy.
    }
}

/// Isolated Windows runner executing one `opengl-rust` `cdylib` inside `--plugin-host`,
/// redirecting `glBindFramebuffer(..., 0)` into an offscreen RGBA8 FBO via `DefaultFboGuard`.
#[cfg(target_os = "windows")]
pub struct StandalonePluginSession {
    _ctx: WglContext,
    gl: GlFns,
    plugin: Option<LoadedPlugin>,
    fbo: GLuint,
    color_tex: GLuint,
    width: u32,
    height: u32,
}

#[cfg(target_os = "windows")]
impl StandalonePluginSession {
    /// # Safety
    /// `hwnd` must be a valid Win32 window handle owned by the calling thread.
    pub unsafe fn new(
        hwnd: isize,
        theme_dir: &Path,
        entry_rel: &str,
        width: i32,
        height: i32,
        dpr: f32,
    ) -> Result<Self, String> {
        let (w, h) = validate_dimensions(width, height)?;
        let so_path = resolve_inside_dir(theme_dir, entry_rel)?;
        let ctx = WglContext::create(hwnd as windows_sys::Win32::Foundation::HWND)?;
        let gl = GlFns::load()?;
        let (fbo, color_tex) = create_offscreen_fbo(&gl, w, h)?;
        let safe_dpr = crate::sanitize_dpi_scale(dpr);
        let plugin = {
            let _guard = DefaultFboGuard::new(fbo);
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, fbo);
            (gl.Viewport)(0, 0, w as GLsizei, h as GLsizei);
            LoadedPlugin::load(&so_path, theme_dir, w as i32, h as i32, safe_dpr)
        };
        match plugin {
            Ok(p) => Ok(Self {
                _ctx: ctx,
                gl,
                plugin: Some(p),
                fbo,
                color_tex,
                width: w,
                height: h,
            }),
            Err(e) => {
                (gl.DeleteFramebuffers)(1, &fbo);
                (gl.DeleteTextures)(1, &color_tex);
                Err(e)
            }
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// # Safety
    /// Must be called on the thread that created this session.
    pub unsafe fn resize(&mut self, width: i32, height: i32, dpr: f32) -> Result<(), String> {
        let (w, h) = validate_dimensions(width, height)?;
        let safe_dpr = crate::sanitize_dpi_scale(dpr);
        if w != self.width || h != self.height {
            (self.gl.BindTexture)(GL_TEXTURE_2D, self.color_tex);
            (self.gl.TexImage2D)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8 as GLint,
                w as GLsizei,
                h as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                std::ptr::null(),
            );
            (self.gl.BindTexture)(GL_TEXTURE_2D, 0);
            self.width = w;
            self.height = h;
        }
        if let Some(plug) = self.plugin.as_mut() {
            plug.last_w = w as i32;
            plug.last_h = h as i32;
            plug.last_dpr = safe_dpr;
            if let Some(rf) = plug.resize_fn {
                let _guard = DefaultFboGuard::new(self.fbo);
                (self.gl.BindFramebuffer)(GL_FRAMEBUFFER, self.fbo);
                (self.gl.Viewport)(0, 0, w as GLsizei, h as GLsizei);
                rf(plug.ctx, w as i32, h as i32, safe_dpr);
            }
        }
        Ok(())
    }

    /// # Safety
    /// Must be called on the thread that created this session.
    pub unsafe fn post_json(&self, msg: &str) {
        if let Some(plug) = self.plugin.as_ref() {
            plug.post_json(msg);
        }
    }

    /// # Safety
    /// Must be called on the thread that created this session.
    pub unsafe fn render_rgba(&mut self, dt: f32, out_rgba: &mut [u8]) -> Result<(), String> {
        let expected = checked_rgba_len(self.width, self.height)
            .ok_or_else(|| format!("plugin frame too large: {}x{}", self.width, self.height))?;
        if out_rgba.len() < expected {
            return Err(format!(
                "output buffer too small: got {}, need {expected}",
                out_rgba.len()
            ));
        }
        let Some(plug) = self.plugin.as_mut() else {
            return Err("plugin not loaded".into());
        };
        let _guard = DefaultFboGuard::new(self.fbo);
        (self.gl.BindFramebuffer)(GL_FRAMEBUFFER, self.fbo);
        (self.gl.Viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
        (plug.render_fn)(plug.ctx, dt.clamp(0.0, 0.25));
        (self.gl.BindFramebuffer)(GL_FRAMEBUFFER, self.fbo);
        (self.gl.PixelStorei)(GL_PACK_ALIGNMENT, 1);
        (self.gl.ReadPixels)(
            0,
            0,
            self.width as GLsizei,
            self.height as GLsizei,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            out_rgba.as_mut_ptr() as *mut c_void,
        );
        (self.gl.PixelStorei)(GL_PACK_ALIGNMENT, 4);
        Ok(())
    }
}

#[cfg(target_os = "windows")]
impl Drop for StandalonePluginSession {
    fn drop(&mut self) {
        unsafe {
            if let Some(plug) = self.plugin.take() {
                plug.destroy();
            }
            if self.fbo != 0 {
                (self.gl.DeleteFramebuffers)(1, &self.fbo);
                self.fbo = 0;
            }
            if self.color_tex != 0 {
                (self.gl.DeleteTextures)(1, &self.color_tex);
                self.color_tex = 0;
            }
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
unsafe fn create_offscreen_fbo(gl: &GlFns, w: u32, h: u32) -> Result<(GLuint, GLuint), String> {
    let mut tex = 0;
    (gl.GenTextures)(1, &mut tex);
    (gl.BindTexture)(GL_TEXTURE_2D, tex);
    (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as GLint);
    (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as GLint);
    (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as GLint);
    (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as GLint);
    (gl.TexImage2D)(
        GL_TEXTURE_2D,
        0,
        GL_RGBA8 as GLint,
        w as GLsizei,
        h as GLsizei,
        0,
        GL_RGBA,
        GL_UNSIGNED_BYTE,
        std::ptr::null(),
    );
    (gl.BindTexture)(GL_TEXTURE_2D, 0);

    let mut fbo = 0;
    (gl.GenFramebuffers)(1, &mut fbo);
    (gl.BindFramebuffer)(GL_FRAMEBUFFER, fbo);
    (gl.FramebufferTexture2D)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, tex, 0);
    let status = (gl.CheckFramebufferStatus)(GL_FRAMEBUFFER);
    (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
    if status != GL_FRAMEBUFFER_COMPLETE {
        (gl.DeleteFramebuffers)(1, &fbo);
        (gl.DeleteTextures)(1, &tex);
        return Err(format!("Offscreen plugin FBO incomplete: 0x{status:x}"));
    }
    Ok((fbo, tex))
}

/// Isolated Linux runner executing one `opengl-rust` `cdylib` inside `deskland_linux.plugin_host`
/// over a headless EGL OpenGL 3.3 Core context, redirecting FBO 0 into an offscreen RGBA8 FBO.
#[cfg(target_os = "linux")]
pub struct StandalonePluginSession {
    ctx: crate::gl::EglHeadlessContext,
    gl: GlFns,
    plugin: Option<LoadedPlugin>,
    fbo: GLuint,
    color_tex: GLuint,
    width: u32,
    height: u32,
}

#[cfg(target_os = "linux")]
impl StandalonePluginSession {
    /// # Safety
    /// Must only be called inside an isolated plugin host process.
    pub unsafe fn new(
        theme_dir: &Path,
        entry_rel: &str,
        width: i32,
        height: i32,
        dpr: f32,
    ) -> Result<Self, String> {
        let (w, h) = validate_dimensions(width, height)?;
        let so_path = resolve_inside_dir(theme_dir, entry_rel)?;
        let ctx = crate::gl::EglHeadlessContext::create()?;
        if !ctx.make_current() {
            return Err("EglHeadlessContext::make_current failed".into());
        }
        let gl = match GlFns::load() {
            Ok(g) => g,
            Err(e) => {
                ctx.release_current();
                return Err(e);
            }
        };
        let (fbo, color_tex) = match create_offscreen_fbo(&gl, w, h) {
            Ok(pair) => pair,
            Err(e) => {
                ctx.release_current();
                return Err(e);
            }
        };
        let safe_dpr = crate::sanitize_dpi_scale(dpr);
        let plugin = {
            let _guard = DefaultFboGuard::new(fbo);
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, fbo);
            (gl.Viewport)(0, 0, w as GLsizei, h as GLsizei);
            LoadedPlugin::load(&so_path, theme_dir, w as i32, h as i32, safe_dpr)
        };
        ctx.release_current();
        match plugin {
            Ok(p) => Ok(Self {
                ctx,
                gl,
                plugin: Some(p),
                fbo,
                color_tex,
                width: w,
                height: h,
            }),
            Err(e) => {
                if ctx.make_current() {
                    (gl.DeleteFramebuffers)(1, &fbo);
                    (gl.DeleteTextures)(1, &color_tex);
                    ctx.release_current();
                }
                Err(e)
            }
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// # Safety
    /// Must be called on the thread that created this session.
    pub unsafe fn resize(&mut self, width: i32, height: i32, dpr: f32) -> Result<(), String> {
        let (w, h) = validate_dimensions(width, height)?;
        let safe_dpr = crate::sanitize_dpi_scale(dpr);
        if !self.ctx.make_current() {
            return Err("EglHeadlessContext::make_current failed".into());
        }
        if w != self.width || h != self.height {
            (self.gl.BindTexture)(GL_TEXTURE_2D, self.color_tex);
            (self.gl.TexImage2D)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8 as GLint,
                w as GLsizei,
                h as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                std::ptr::null(),
            );
            (self.gl.BindTexture)(GL_TEXTURE_2D, 0);
            self.width = w;
            self.height = h;
        }
        if let Some(plug) = self.plugin.as_mut() {
            plug.last_w = w as i32;
            plug.last_h = h as i32;
            plug.last_dpr = safe_dpr;
            if let Some(rf) = plug.resize_fn {
                let _guard = DefaultFboGuard::new(self.fbo);
                (self.gl.BindFramebuffer)(GL_FRAMEBUFFER, self.fbo);
                (self.gl.Viewport)(0, 0, w as GLsizei, h as GLsizei);
                rf(plug.ctx, w as i32, h as i32, safe_dpr);
            }
        }
        self.ctx.release_current();
        Ok(())
    }

    /// # Safety
    /// Must be called on the thread that created this session.
    pub unsafe fn post_json(&self, msg: &str) {
        if let Some(plug) = self.plugin.as_ref() {
            plug.post_json(msg);
        }
    }

    /// # Safety
    /// Must be called on the thread that created this session.
    pub unsafe fn render_rgba(&mut self, dt: f32, out_rgba: &mut [u8]) -> Result<(), String> {
        let expected = checked_rgba_len(self.width, self.height)
            .ok_or_else(|| format!("plugin frame too large: {}x{}", self.width, self.height))?;
        if out_rgba.len() < expected {
            return Err(format!(
                "output buffer too small: got {}, need {expected}",
                out_rgba.len()
            ));
        }
        let Some(plug) = self.plugin.as_mut() else {
            return Err("plugin not loaded".into());
        };
        if !self.ctx.make_current() {
            return Err("EglHeadlessContext::make_current failed".into());
        }
        let _guard = DefaultFboGuard::new(self.fbo);
        (self.gl.BindFramebuffer)(GL_FRAMEBUFFER, self.fbo);
        (self.gl.Viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
        (plug.render_fn)(plug.ctx, dt.clamp(0.0, 0.25));
        (self.gl.BindFramebuffer)(GL_FRAMEBUFFER, self.fbo);
        (self.gl.PixelStorei)(GL_PACK_ALIGNMENT, 1);
        (self.gl.ReadPixels)(
            0,
            0,
            self.width as GLsizei,
            self.height as GLsizei,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            out_rgba.as_mut_ptr() as *mut c_void,
        );
        (self.gl.PixelStorei)(GL_PACK_ALIGNMENT, 4);
        self.ctx.release_current();
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Drop for StandalonePluginSession {
    fn drop(&mut self) {
        unsafe {
            if self.ctx.make_current() {
                if let Some(plug) = self.plugin.take() {
                    plug.destroy();
                }
                if self.fbo != 0 {
                    (self.gl.DeleteFramebuffers)(1, &self.fbo);
                    self.fbo = 0;
                }
                if self.color_tex != 0 {
                    (self.gl.DeleteTextures)(1, &self.color_tex);
                    self.color_tex = 0;
                }
                self.ctx.release_current();
            } else if let Some(plug) = self.plugin.take() {
                plug.destroy();
            }
        }
    }
}

const PLUGIN_FALLBACK_FRAG: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;
uniform float u_time;
void main() {
    float g = 0.5 + 0.5 * sin(v_uv.x * 5.0 - u_time * 1.1);
    fragColor = vec4(mix(vec3(0.07, 0.08, 0.13), vec3(0.14, 0.11, 0.22), g * 0.6), 1.0);
}
"#;

const PLUGIN_BLIT_FRAG: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;
uniform sampler2D u_tex0;
void main() {
    fragColor = vec4(texture(u_tex0, v_uv).rgb, 1.0);
}
"#;

pub struct CustomPluginRenderer {
    vao: GLuint,
    fallback_prog: GLuint,
    blit_prog: GLuint,
    remote_tex: GLuint,
    remote_tex_w: u32,
    remote_tex_h: u32,
    remote_seq: u64,
    loaded: Option<LoadedPlugin>,
    loaded_rev: u64,
    last_time: f32,
    pub last_error: Option<String>,
}

impl CustomPluginRenderer {
    pub unsafe fn new(gl: &GlFns) -> Result<Self, String> {
        let mut vao = 0;
        (gl.GenVertexArrays)(1, &mut vao);
        let fallback_prog = gl.compile_program(FULLSCREEN_VERT, PLUGIN_FALLBACK_FRAG)?;
        let blit_prog = match gl.compile_program(FULLSCREEN_VERT, PLUGIN_BLIT_FRAG) {
            Ok(p) => p,
            Err(e) => {
                (gl.DeleteProgram)(fallback_prog);
                (gl.DeleteVertexArrays)(1, &vao);
                return Err(e);
            }
        };
        Ok(Self {
            vao,
            fallback_prog,
            blit_prog,
            remote_tex: 0,
            remote_tex_w: 0,
            remote_tex_h: 0,
            remote_seq: 0,
            loaded: None,
            loaded_rev: 0,
            last_time: 0.0,
            last_error: None,
        })
    }

    unsafe fn unload(&mut self) {
        if let Some(plug) = self.loaded.take() {
            plug.destroy();
        }
    }

    unsafe fn upload_remote_frame(&mut self, gl: &GlFns, frame: &PluginFrameData) {
        if self.remote_tex == 0 {
            (gl.GenTextures)(1, &mut self.remote_tex);
            (gl.BindTexture)(GL_TEXTURE_2D, self.remote_tex);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as GLint);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as GLint);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as GLint);
            (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as GLint);
        } else {
            (gl.BindTexture)(GL_TEXTURE_2D, self.remote_tex);
        }
        (gl.PixelStorei)(GL_UNPACK_ALIGNMENT, 1);
        if self.remote_tex_w != frame.width || self.remote_tex_h != frame.height {
            (gl.TexImage2D)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8 as GLint,
                frame.width as GLsizei,
                frame.height as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                frame.rgba.as_ptr() as *const c_void,
            );
            self.remote_tex_w = frame.width;
            self.remote_tex_h = frame.height;
        } else {
            (gl.TexSubImage2D)(
                GL_TEXTURE_2D,
                0,
                0,
                0,
                frame.width as GLsizei,
                frame.height as GLsizei,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                frame.rgba.as_ptr() as *const c_void,
            );
        }
        (gl.PixelStorei)(GL_UNPACK_ALIGNMENT, 4);
        (gl.BindTexture)(GL_TEXTURE_2D, 0);
        self.remote_seq = frame.seq;
    }

    unsafe fn reload_if_needed(&mut self, st: &mut AppState) {
        let spec: &CustomGlSpec = &st.custom_gl;
        if self.loaded_rev == spec.rev && (self.loaded.is_some() || self.last_error.is_some()) {
            return;
        }
        self.unload();
        self.loaded_rev = spec.rev;
        self.last_error = None;

        let so_path = match resolve_inside_dir(&spec.theme_dir, &spec.entry) {
            Ok(p) => p,
            Err(e) => {
                self.last_error = Some(e);
                return;
            }
        };

        match LoadedPlugin::load(
            &so_path,
            &spec.theme_dir,
            st.width_px,
            st.height_px,
            st.dpi_scale,
        ) {
            Ok(plug) => {
                // Push current state snapshot (settings, icons, solar, lowMode) right after load.
                if !st.raw_params.is_empty() {
                    if let Ok(s) = serde_json::to_string(&serde_json::json!({
                        "t": "settings",
                        "v": &st.raw_params,
                    })) {
                        plug.post_json(&s);
                    }
                }
                if !st.icons.is_empty() {
                    let rects: Vec<[f32; 4]> = st
                        .icons
                        .iter()
                        .map(|r| [r.x, r.y, r.x + r.w, r.y + r.h])
                        .collect();
                    if let Ok(s) = serde_json::to_string(&serde_json::json!({
                        "t": "icons",
                        "vis": true,
                        "r": rects,
                        "n": &st.icon_names,
                    })) {
                        plug.post_json(&s);
                    }
                }
                self.loaded = Some(plug);
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    pub unsafe fn render(&mut self, gl: &GlFns, st: &mut AppState) {
        let pw = st.width_px.max(16);
        let ph = st.height_px.max(16);

        // Isolated out-of-process mode (Windows host): never load untrusted DLLs in-process.
        if let Some(slot) = st.plugin_frame.clone() {
            self.unload();
            st.custom_plugin_inbox.clear();
            if let Some(frame) = slot.latest_if_newer(self.remote_seq) {
                self.upload_remote_frame(gl, &frame);
            }
            if slot.latest().is_some() && self.remote_tex != 0 {
                (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
                (gl.Viewport)(0, 0, pw, ph);
                (gl.Disable)(GL_BLEND);
                (gl.UseProgram)(self.blit_prog);
                (gl.ActiveTexture)(GL_TEXTURE0);
                (gl.BindTexture)(GL_TEXTURE_2D, self.remote_tex);
                (gl.Uniform1i)(gl.uniform_loc(self.blit_prog, "u_tex0"), 0);
                (gl.BindVertexArray)(self.vao);
                (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
                (gl.BindTexture)(GL_TEXTURE_2D, 0);
                return;
            }
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
            (gl.Viewport)(0, 0, pw, ph);
            (gl.Disable)(GL_BLEND);
            (gl.UseProgram)(self.fallback_prog);
            (gl.Uniform1f)(gl.uniform_loc(self.fallback_prog, "u_time"), st.sim_time);
            (gl.BindVertexArray)(self.vao);
            (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
            return;
        }

        if !in_process_plugins_allowed() {
            self.unload();
            st.custom_plugin_inbox.clear();
            self.last_error =
                Some("In-process native plugins are disabled; isolated PluginHost required.".into());
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
            (gl.Viewport)(0, 0, pw, ph);
            (gl.Disable)(GL_BLEND);
            (gl.UseProgram)(self.fallback_prog);
            (gl.Uniform1f)(gl.uniform_loc(self.fallback_prog, "u_time"), st.sim_time);
            (gl.BindVertexArray)(self.vao);
            (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
            return;
        }

        self.reload_if_needed(st);

        let dt = (st.sim_time - self.last_time).clamp(0.0, 0.25);
        self.last_time = st.sim_time;

        if let Some(plug) = self.loaded.as_mut() {
            if plug.last_w != pw
                || plug.last_h != ph
                || (plug.last_dpr - st.dpi_scale).abs() > 0.01
            {
                plug.last_w = pw;
                plug.last_h = ph;
                plug.last_dpr = st.dpi_scale;
                if let Some(rf) = plug.resize_fn {
                    rf(plug.ctx, pw, ph, st.dpi_scale);
                }
            }
            while let Some(msg) = st.custom_plugin_inbox.pop_front() {
                plug.post_json(&msg);
            }
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
            (gl.Viewport)(0, 0, pw, ph);
            (plug.render_fn)(plug.ctx, dt);
            // Restore safe default GL state after external plugin draw
            (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
            (gl.Disable)(GL_SCISSOR_TEST);
            (gl.Disable)(GL_DEPTH_TEST);
            (gl.Disable)(GL_CULL_FACE);
            (gl.Disable)(GL_BLEND);
            (gl.UseProgram)(0);
            (gl.BindVertexArray)(0);
            (gl.ActiveTexture)(GL_TEXTURE0);
            return;
        }

        st.custom_plugin_inbox.clear();
        (gl.BindFramebuffer)(GL_FRAMEBUFFER, 0);
        (gl.Viewport)(0, 0, pw, ph);
        (gl.Disable)(GL_BLEND);
        (gl.UseProgram)(self.fallback_prog);
        (gl.Uniform1f)(gl.uniform_loc(self.fallback_prog, "u_time"), st.sim_time);
        (gl.BindVertexArray)(self.vao);
        (gl.DrawArrays)(GL_TRIANGLES, 0, 3);
    }

    pub unsafe fn destroy(&mut self, gl: &GlFns) {
        self.unload();
        if self.remote_tex != 0 {
            (gl.DeleteTextures)(1, &self.remote_tex);
            self.remote_tex = 0;
        }
        if self.blit_prog != 0 {
            (gl.DeleteProgram)(self.blit_prog);
            self.blit_prog = 0;
        }
        if self.fallback_prog != 0 {
            (gl.DeleteProgram)(self.fallback_prog);
            self.fallback_prog = 0;
        }
        if self.vao != 0 {
            (gl.DeleteVertexArrays)(1, &self.vao);
            self.vao = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_frame_slot_validates_and_tracks_sequence() {
        let slot = PluginFrameSlot::new();
        assert!(slot.latest().is_none());
        assert!(slot.submit(0, 64, vec![]).is_err());
        assert!(slot.submit(64, 64, vec![0u8; 16]).is_err());
        let seq1 = slot.submit(2, 2, vec![1u8; 16]).expect("valid 2x2 frame");
        assert_eq!(seq1, 1);
        assert!(slot.latest_if_newer(0).is_some());
        assert!(slot.latest_if_newer(seq1).is_none());
        let seq2 = slot.submit(2, 2, vec![2u8; 16]).expect("second frame");
        assert_eq!(seq2, 2);
        assert_eq!(slot.latest_if_newer(seq1).unwrap().rgba[0], 2);
        slot.clear();
        assert!(slot.latest().is_none());
    }
}
