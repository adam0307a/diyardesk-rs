mod ai_mascots;
#[cfg(any(target_os = "android", target_os = "linux"))]
mod android_jni;
mod ascii_cat_knight;
mod ascii_lab;
mod audio_reactive;
mod aurora;
mod beach;
mod cat_shore;
mod claymorph;
mod cosmic_eye;
mod custom_glsl;
mod custom_plugin;
pub use custom_plugin::{PluginFrameData, PluginFrameSlot};
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use custom_plugin::StandalonePluginSession;
mod desert;
mod eye_within_words;
mod gl;
mod glade;
mod icon_islands;
mod istanbul;
mod lavalamp;
mod lily;
mod liquidglass;
mod lull_focus;
mod meadow;
mod neobrutalism;
mod neumorph;
mod papercut;
mod persephone;
mod pocket;
mod polarnight;
mod quiet_snow;
mod renderer;
mod rift;
mod roach;
mod rosebrook;
mod shaders;
mod software_world;
mod solar_system;
mod state;
mod strike;
mod studio_glass;
mod text;
mod theme_registry;
mod themes;
mod thinking_orbs;
mod transition;
mod turkish_flag;
mod zen_archipelago;
mod voxelcraft;
mod winter;


mod engine;
mod ffi;
#[cfg(test)]
mod lib_tests;

pub use engine::{
    checked_surface_rgba_len, validate_surface_dimensions, GlEmbeddedEngine,
};
#[cfg(not(target_os = "windows"))]
pub use engine::GlHeadlessEngine;
#[cfg(target_os = "windows")]
pub use engine::GlEngine;
pub use ffi::*;
pub use theme_registry::NATIVE_GL_THEMES;

pub(crate) use engine::{
    checked_rgba_len, sanitize_dpi_scale, validate_dimensions, MIN_DIM_PX,
};
#[cfg(test)]
pub(crate) use engine::*;
#[cfg(test)]
pub(crate) use std::ffi::c_void;
#[cfg(test)]
pub(crate) use std::sync::Mutex;

#[cfg(test)]
pub(crate) fn skip_gpu_tests_in_headless_ci() -> bool {
    std::env::var_os("DDGL_NO_GPU").is_some()
}

#[cfg(all(test, not(target_os = "windows")))]
pub(crate) static LINUX_EGL_TEST_LOCK: Mutex<()> = Mutex::new(());
