use crate::profile::log_write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR, PROPVARIANT};
#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::Media::MediaFoundation::{
    IMFPMediaPlayer, MFPCreateMediaPlayer, MFP_CREATION_OPTIONS, MFP_MEDIAPLAYER_STATE_STOPPED,
    MFP_POSITIONTYPE_100NS,
};

/// Hardware-accelerated native Windows video wallpaper host.
/// Supports built-in Windows Media Foundation (`mfplay.dll`) with zero external dependencies,
/// plus optional `mpv.exe --wid=<hwnd>` when `prefer_mpv` is enabled and `mpv.exe` is installed.
pub struct NativeVideoHost {
    backend: VideoBackend,
    paused: bool,
    rate: f32,
}

enum VideoBackend {
    None,
    #[cfg(windows)]
    MfPlay {
        player: IMFPMediaPlayer,
    },
    Mpv {
        child: Child,
        video_path: PathBuf,
        hwnd: isize,
    },
}

impl NativeVideoHost {
    pub fn empty() -> Self {
        Self {
            backend: VideoBackend::None,
            paused: false,
            rate: 1.0,
        }
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.backend, VideoBackend::None)
    }

    pub fn find_mpv_exe() -> Option<PathBuf> {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let local = dir.join("mpv.exe");
                if local.exists() {
                    return Some(local);
                }
            }
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for entry in std::env::split_paths(&path_var) {
                let cand = entry.join("mpv.exe");
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
        None
    }

    pub fn start(&mut self, hwnd: isize, video_path: &Path, prefer_mpv: bool, rate: f32) -> bool {
        self.stop();
        self.rate = rate.clamp(0.25, 2.0);
        if !video_path.exists() || hwnd == 0 {
            return false;
        }
        if prefer_mpv {
            if let Some(mpv) = Self::find_mpv_exe() {
                if self.start_mpv(&mpv, hwnd, video_path) {
                    return true;
                }
            }
        }
        #[cfg(windows)]
        {
            if self.start_mfplay(hwnd, video_path) {
                return true;
            }
        }
        if let Some(mpv) = Self::find_mpv_exe() {
            return self.start_mpv(&mpv, hwnd, video_path);
        }
        false
    }

    fn start_mpv(&mut self, mpv_exe: &Path, hwnd: isize, video_path: &Path) -> bool {
        let mut cmd = Command::new(mpv_exe);
        cmd.arg(format!("--wid={}", hwnd))
            .arg("--loop-file=inf")
            .arg("--no-audio")
            .arg("--hwdec=auto-safe")
            .arg("--vo=gpu-next")
            .arg("--no-osc")
            .arg("--no-osd-bar")
            .arg("--keep-open=no")
            .arg("--really-quiet")
            .arg(format!("--speed={:.2}", self.rate))
            .arg(video_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW

        match cmd.spawn() {
            Ok(child) => {
                log_write(&format!(
                    "NativeVideoHost started mpv for {}",
                    video_path.display()
                ));
                self.backend = VideoBackend::Mpv {
                    child,
                    video_path: video_path.to_path_buf(),
                    hwnd,
                };
                true
            }
            Err(e) => {
                log_write(&format!("mpv spawn failed: {}", e));
                false
            }
        }
    }

    #[cfg(windows)]
    fn start_mfplay(&mut self, hwnd: isize, video_path: &Path) -> bool {
        let url = HSTRING::from(video_path.to_string_lossy().as_ref());
        unsafe {
            let mut player_out: Option<IMFPMediaPlayer> = None;
            let res = MFPCreateMediaPlayer(
                PCWSTR(url.as_ptr()),
                !self.paused,
                MFP_CREATION_OPTIONS(0),
                None,
                HWND(hwnd as *mut _),
                Some(&mut player_out),
            );
            match (res, player_out) {
                (Ok(()), Some(player)) => {
                    let _ = player.SetMute(true);
                    let _ = player.SetRate(self.rate);
                    if self.paused {
                        let _ = player.Pause();
                    }
                    log_write(&format!(
                        "NativeVideoHost started MediaFoundation for {}",
                        video_path.display()
                    ));
                    self.backend = VideoBackend::MfPlay { player };
                    true
                }
                (Err(e), _) => {
                    log_write(&format!("MFPCreateMediaPlayer failed: {}", e));
                    false
                }
                _ => false,
            }
        }
    }

    /// Periodic tick to keep Media Foundation playback seamlessly looping.
    pub fn tick_loop(&self) {
        if self.paused {
            return;
        }
        #[cfg(windows)]
        if let VideoBackend::MfPlay { player } = &self.backend {
            unsafe {
                if player.GetState() == Ok(MFP_MEDIAPLAYER_STATE_STOPPED) {
                    let zero = PROPVARIANT::from(0i64);
                    let _ = player.SetPosition(&MFP_POSITIONTYPE_100NS, &zero);
                    let _ = player.SetMute(true);
                    let _ = player.Play();
                }
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        match &mut self.backend {
            VideoBackend::None => {}
            #[cfg(windows)]
            VideoBackend::MfPlay { player } => unsafe {
                if paused {
                    let _ = player.Pause();
                } else {
                    let _ = player.Play();
                }
            },
            VideoBackend::Mpv {
                child,
                video_path,
                hwnd,
            } => {
                if paused {
                    let _ = child.kill();
                    let _ = child.wait();
                } else {
                    let vp = video_path.clone();
                    let hw = *hwnd;
                    if let Some(mpv) = Self::find_mpv_exe() {
                        let _ = self.start_mpv(&mpv, hw, &vp);
                    }
                }
            }
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.clamp(0.25, 2.0);
        #[cfg(windows)]
        if let VideoBackend::MfPlay { player } = &self.backend {
            unsafe {
                let _ = player.SetRate(self.rate);
            }
        }
    }

    pub fn update_video(&self) {
        #[cfg(windows)]
        if let VideoBackend::MfPlay { player } = &self.backend {
            unsafe {
                let _ = player.UpdateVideo();
            }
        }
    }

    pub fn stop(&mut self) {
        match std::mem::replace(&mut self.backend, VideoBackend::None) {
            VideoBackend::None => {}
            #[cfg(windows)]
            VideoBackend::MfPlay { player } => unsafe {
                let _ = player.Shutdown();
            },
            VideoBackend::Mpv { mut child, .. } => {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

impl Drop for NativeVideoHost {
    fn drop(&mut self) {
        self.stop();
    }
}
