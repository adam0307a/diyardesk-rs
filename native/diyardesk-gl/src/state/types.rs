use std::time::Instant;

#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        self.w > 0.0 && self.h > 0.0 && px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

pub struct DecodedArt {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct MediaInfo {
    pub active: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub pos: f64,
    pub dur: f64,
    pub sync_at: Instant,
    pub wave_phase: f32,
    pub wave_amp: f32,
    pub play_morph: f32, // 0 = circle (paused), 1 = squircle (playing)
    pub art_angle: f32,
    pub last_art_hash: u64,
    pub pending_art: Option<DecodedArt>,
    pub has_art_tex: bool,
}

impl Default for MediaInfo {
    fn default() -> Self {
        Self {
            active: false,
            playing: false,
            title: "Medya bekleniyor...".into(),
            artist: "Spotify / YouTube oynatın".into(),
            pos: 0.0,
            dur: 0.0,
            sync_at: Instant::now(),
            wave_phase: 0.0,
            wave_amp: 0.0,
            play_morph: 0.0,
            art_angle: 0.0,
            last_art_hash: 0,
            pending_art: None,
            has_art_tex: false,
        }
    }
}

impl MediaInfo {
    pub fn current_pos(&self) -> f64 {
        if !self.active {
            return 0.0;
        }
        let mut p = self.pos;
        if self.playing {
            p += self.sync_at.elapsed().as_secs_f64();
        }
        if self.dur > 0.0 {
            p = p.min(self.dur);
        }
        p.max(0.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WidgetId {
    Clock,
    Media,
    Calendar,
    Tasks,
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    None,
    Cmd,
    Note,
    TaskNew,
    EventTime,
    EventTitle,
}

#[derive(Clone, Copy)]
pub struct DragInfo {
    pub wid: WidgetId,
    pub offset_x: f32,
    pub offset_y: f32,
}
