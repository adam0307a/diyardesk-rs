//! DiyarDesk pure Rust Windows host library.

pub mod bridges;
pub mod daemon;
pub mod gl_host;
pub mod i18n;
pub mod icons;
pub mod ipc;
pub mod lan_sync;
pub mod memory;
pub mod osd;
pub mod plugin_host;
pub mod profile;
pub mod settings;
pub mod shells;
pub mod themes;
pub mod tray;
pub mod ui_settings;
pub mod ui_switcher;
pub mod video;
pub mod wallpaper;

pub const APP_VERSION: &str = env!("DIYARDESK_VERSION");
