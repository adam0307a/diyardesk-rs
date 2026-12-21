use std::ffi::{c_char, CStr, CString};

/// Safe RAII handle over `diyardesk_gl::GlEngine` (dedicated WGL render thread bound to a Win32 HWND).
pub struct GlWallpaperHost {
    ptr: *mut diyardesk_gl::GlEngine,
}

unsafe impl Send for GlWallpaperHost {}

impl GlWallpaperHost {
    pub fn create(hwnd: isize, width_px: i32, height_px: i32, dpi_scale: f32) -> Option<Self> {
        if hwnd == 0 {
            return None;
        }
        let ptr = unsafe {
            diyardesk_gl::ddgl_create(
                hwnd,
                width_px.max(64),
                height_px.max(64),
                dpi_scale.max(0.5),
            )
        };
        if ptr.is_null() {
            None
        } else {
            Some(Self { ptr })
        }
    }

    pub fn resize(&self, width_px: i32, height_px: i32, dpi_scale: f32) {
        unsafe {
            diyardesk_gl::ddgl_resize(
                self.ptr,
                width_px.max(64),
                height_px.max(64),
                dpi_scale.max(0.5),
            );
        }
    }

    pub fn set_paused(&self, paused: bool) {
        unsafe {
            diyardesk_gl::ddgl_set_paused(self.ptr, if paused { 1 } else { 0 });
        }
    }

    pub fn set_low_mode(&self, low: bool) {
        unsafe {
            diyardesk_gl::ddgl_set_low_mode(self.ptr, if low { 1 } else { 0 });
        }
    }

    pub fn post_json(&self, json: &str) {
        if let Ok(c) = CString::new(json) {
            unsafe {
                diyardesk_gl::ddgl_post_json(self.ptr, c.as_ptr());
            }
        }
    }

    pub fn send_mouse(&self, kind: i32, css_x: f32, css_y: f32) -> bool {
        unsafe { diyardesk_gl::ddgl_mouse(self.ptr, kind, css_x, css_y) != 0 }
    }

    pub fn send_key(&self, kind: i32, vk: i32, text: &str) {
        let c = CString::new(text).ok();
        let ptr = c.as_ref().map(|s| s.as_ptr()).unwrap_or(std::ptr::null());
        unsafe {
            diyardesk_gl::ddgl_key(self.ptr, kind, vk, ptr);
        }
    }

    pub fn plugin_frame_slot(&self) -> Option<std::sync::Arc<diyardesk_gl::PluginFrameSlot>> {
        unsafe { diyardesk_gl::ddgl_plugin_frame_slot(self.ptr) }
    }

    pub fn poll_events(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 32768];
        for _ in 0..64 {
            let n = unsafe {
                diyardesk_gl::ddgl_poll_event(
                    self.ptr,
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len() as i32,
                )
            };
            if n <= 0 {
                break;
            }
            let cstr = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) };
            if let Ok(s) = cstr.to_str() {
                if !s.is_empty() {
                    out.push(s.to_string());
                }
            }
        }
        out
    }
}

impl Drop for GlWallpaperHost {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                diyardesk_gl::ddgl_destroy(self.ptr);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

/// Safe RAII handle over `diyardesk_gl::GlEmbeddedEngine` (renders inside an existing OpenGL 3.3 Core context,
/// e.g. an `egui_glow` offscreen FBO inside the Settings window).
pub struct GlEmbeddedPreview {
    ptr: *mut diyardesk_gl::GlEmbeddedEngine,
}

unsafe impl Send for GlEmbeddedPreview {}

impl GlEmbeddedPreview {
    /// Creates an embedded OpenGL 3.3 preview engine inside the caller's current GL context.
    ///
    /// # Safety
    /// Must be called on a thread with an active, valid OpenGL 3.3 Core context.
    pub unsafe fn create(width_px: i32, height_px: i32, dpi_scale: f32) -> Option<Self> {
        let ptr = diyardesk_gl::ddgl_embedded_create(
            width_px.max(64),
            height_px.max(64),
            dpi_scale.max(0.5),
        );
        if ptr.is_null() {
            None
        } else {
            Some(Self { ptr })
        }
    }

    pub fn resize(&self, width_px: i32, height_px: i32, dpi_scale: f32) {
        unsafe {
            diyardesk_gl::ddgl_embedded_resize(
                self.ptr,
                width_px.max(64),
                height_px.max(64),
                dpi_scale.max(0.5),
            );
        }
    }

    pub fn set_paused(&self, paused: bool) {
        unsafe {
            diyardesk_gl::ddgl_embedded_set_paused(self.ptr, if paused { 1 } else { 0 });
        }
    }

    pub fn set_low_mode(&self, low: bool) {
        unsafe {
            diyardesk_gl::ddgl_embedded_set_low_mode(self.ptr, if low { 1 } else { 0 });
        }
    }

    pub fn post_json(&self, json: &str) {
        if let Ok(c) = CString::new(json) {
            unsafe {
                diyardesk_gl::ddgl_embedded_post_json(self.ptr, c.as_ptr());
            }
        }
    }

    pub fn send_mouse(&self, kind: i32, css_x: f32, css_y: f32) -> bool {
        unsafe { diyardesk_gl::ddgl_embedded_mouse(self.ptr, kind, css_x, css_y) != 0 }
    }

    /// Renders one frame into `target_fbo` inside the active OpenGL context.
    ///
    /// # Safety
    /// Must be called on the thread owning the OpenGL context created for this preview.
    pub unsafe fn render(&self, dt: f32, target_fbo: u32) -> bool {
        diyardesk_gl::ddgl_embedded_render(self.ptr, dt, target_fbo) != 0
    }

    /// Destroys GPU resources while the OpenGL context is still current.
    ///
    /// # Safety
    /// Must be called on the thread owning the active OpenGL context before context teardown.
    pub unsafe fn destroy_gl(&mut self) {
        if !self.ptr.is_null() {
            diyardesk_gl::ddgl_embedded_destroy(self.ptr);
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl Drop for GlEmbeddedPreview {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                diyardesk_gl::ddgl_embedded_destroy(self.ptr);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}
