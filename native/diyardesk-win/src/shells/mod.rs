//! Optional pure-Rust Windows desktop shells (Ambxst, ML4W, Caelestia)
//! ported from legacy C#/WPF into native Win32 + egui/glow.

pub mod ambxst;
pub mod app_dock;
pub mod caelestia;
pub mod icons;
pub mod launcher;
pub mod ml4w;
pub mod palettes;
pub mod panel;
pub mod radios;
pub mod sys;
pub mod workspace;

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Ambxst,
    Ml4w,
    Caelestia,
}

impl ShellKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "ambxst" => Some(Self::Ambxst),
            "ml4w" => Some(Self::Ml4w),
            "caelestia" => Some(Self::Caelestia),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ambxst => "ambxst",
            Self::Ml4w => "ml4w",
            Self::Caelestia => "caelestia",
        }
    }

    pub fn settings_enabled_key(&self) -> &'static str {
        match self {
            Self::Ambxst => "ambxstEnabled",
            Self::Ml4w => "ml4wEnabled",
            Self::Caelestia => "caelestiaEnabled",
        }
    }
}

pub fn run_shell_window(kind: ShellKind, resources_dir: PathBuf) -> Result<(), String> {
    match kind {
        ShellKind::Ambxst => ambxst::run_ambxst_shell(resources_dir),
        ShellKind::Ml4w => ml4w::run_ml4w_shell(resources_dir),
        ShellKind::Caelestia => caelestia::run_caelestia_shell(resources_dir),
    }
}
