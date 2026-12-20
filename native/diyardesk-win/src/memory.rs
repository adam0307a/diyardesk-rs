//! Memory housekeeping shared by the wallpaper daemon and the desktop shells.
//!
//! Loading a theme, compiling shaders or opening a shell panel touches many pages once
//! (driver init, image decoding, glyph rasterizing) that are never read again. Windows trims
//! them from the working set on its own after a few minutes; [`trim_working_set`] asks for
//! it right away, so Task Manager shows the steady-state figure. It frees no commit charge:
//! the pages move to the standby list and fault back in if used. Real savings come from
//! dropping caches first, which [`IdleReclaim`] schedules for the shells.

use std::time::{Duration, Instant};

/// Asks Windows to drop this process's untouched pages from its working set now.
pub fn trim_working_set() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        // (-1, -1) is the documented request to trim the working set as far as possible.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// What a shell should do this frame, as decided by [`IdleReclaim::poll`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReclaimStep {
    /// Nothing to do.
    Idle,
    /// Drop texture caches (thumbnails, app icons) and repaint once so egui frees them.
    Release,
    /// The frees reached the GPU driver last frame: trim the working set.
    Trim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Armed,
    Released,
    Done,
}

/// Fires once after every panel has stayed closed for `delay`: first [`ReclaimStep::Release`],
/// then on the next frame [`ReclaimStep::Trim`]. Opening a panel re-arms it. The delay keeps
/// a quickly reopened launcher from re-decoding its icons.
pub struct IdleReclaim {
    delay: Duration,
    closed_since: Option<Instant>,
    stage: Stage,
}

impl IdleReclaim {
    pub const DEFAULT_DELAY: Duration = Duration::from_secs(8);

    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            closed_since: None,
            stage: Stage::Armed,
        }
    }

    pub fn poll(&mut self, panel_open: bool, now: Instant) -> ReclaimStep {
        if panel_open {
            self.closed_since = None;
            self.stage = Stage::Armed;
            return ReclaimStep::Idle;
        }
        let since = *self.closed_since.get_or_insert(now);
        match self.stage {
            Stage::Armed if now.saturating_duration_since(since) >= self.delay => {
                self.stage = Stage::Released;
                ReclaimStep::Release
            }
            Stage::Released => {
                self.stage = Stage::Done;
                ReclaimStep::Trim
            }
            _ => ReclaimStep::Idle,
        }
    }

    /// How long until the next step is due, so an idle egui window can schedule a repaint
    /// instead of waiting for input that may never come.
    pub fn wake_in(&self, now: Instant) -> Option<Duration> {
        match (self.stage, self.closed_since) {
            (Stage::Armed, Some(since)) => Some(
                self.delay
                    .saturating_sub(now.saturating_duration_since(since)),
            ),
            (Stage::Released, _) => Some(Duration::ZERO),
            _ => None,
        }
    }
}

impl Default for IdleReclaim {
    fn default() -> Self {
        Self::new(Self::DEFAULT_DELAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_reclaim_releases_then_trims_once_per_close() {
        let t0 = Instant::now();
        let s = Duration::from_secs(1);
        let mut r = IdleReclaim::new(Duration::from_secs(8));

        assert_eq!(r.poll(true, t0), ReclaimStep::Idle);
        assert_eq!(
            r.wake_in(t0),
            None,
            "nothing scheduled while a panel is open"
        );

        assert_eq!(r.poll(false, t0 + s), ReclaimStep::Idle);
        assert_eq!(r.wake_in(t0 + 3 * s), Some(6 * s));
        assert_eq!(r.poll(false, t0 + 5 * s), ReclaimStep::Idle);
        assert_eq!(r.poll(false, t0 + 9 * s), ReclaimStep::Release);
        assert_eq!(r.wake_in(t0 + 9 * s), Some(Duration::ZERO));
        assert_eq!(r.poll(false, t0 + 9 * s), ReclaimStep::Trim);
        assert_eq!(r.poll(false, t0 + 60 * s), ReclaimStep::Idle, "fires once");
        assert_eq!(r.wake_in(t0 + 60 * s), None);

        // Reopening re-arms; a reopen before the delay cancels the pending release.
        assert_eq!(r.poll(true, t0 + 61 * s), ReclaimStep::Idle);
        assert_eq!(r.poll(false, t0 + 62 * s), ReclaimStep::Idle);
        assert_eq!(r.poll(true, t0 + 65 * s), ReclaimStep::Idle);
        assert_eq!(r.poll(false, t0 + 66 * s), ReclaimStep::Idle);
        assert_eq!(r.poll(false, t0 + 73 * s), ReclaimStep::Idle);
        assert_eq!(r.poll(false, t0 + 74 * s), ReclaimStep::Release);
    }

    #[test]
    fn trim_working_set_is_safe_to_call() {
        trim_working_set();
        trim_working_set();
    }
}
