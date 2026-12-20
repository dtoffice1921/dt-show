//! Synthetic player for builds without AVFoundation, enabled with
//! `DT_SHOW_FAKE_MEDIA=1`: a 12-second moving color pattern with a clock, so the
//! playback UI and auto-advance can be exercised on Linux.

use std::time::{Duration, Instant};

use egui::{Color32, ColorImage};

use super::{Player, Status};

const LENGTH: f64 = 12.0;
const FRAME_EVERY: Duration = Duration::from_millis(33);

pub fn enabled() -> bool {
    std::env::var_os("DT_SHOW_FAKE_MEDIA").is_some()
}

pub struct FakePlayer {
    video: bool,
    /// Position when `started` was set (or the paused position).
    base: f64,
    started: Option<Instant>,
    last_frame: Option<Instant>,
}

impl FakePlayer {
    pub fn new(video: bool) -> Self {
        Self {
            video,
            base: 0.0,
            started: None,
            last_frame: None,
        }
    }
}

impl Player for FakePlayer {
    fn status(&self) -> Status {
        Status::Ready
    }
    fn play(&mut self) {
        if self.started.is_none() {
            self.started = Some(Instant::now());
        }
    }
    fn pause(&mut self) {
        self.base = self.position();
        self.started = None;
    }
    fn position(&self) -> f64 {
        let run = self.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
        (self.base + run).min(LENGTH)
    }
    fn duration(&self) -> Option<f64> {
        Some(LENGTH)
    }
    fn seek(&mut self, secs: f64) {
        self.base = secs.clamp(0.0, LENGTH);
        if self.started.is_some() {
            self.started = Some(Instant::now());
        }
        self.last_frame = None;
    }
    fn set_volume(&mut self, _volume: f32) {}
    fn at_end(&self) -> bool {
        self.position() >= LENGTH
    }
    fn take_frame(&mut self) -> Option<ColorImage> {
        if !self.video || self.last_frame.is_some_and(|t| t.elapsed() < FRAME_EVERY) {
            return None;
        }
        self.last_frame = Some(Instant::now());
        let (w, h) = (320usize, 180usize);
        let t = self.position() / LENGTH;
        let bar = ((t * w as f64) as usize).min(w);
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let c = if y > h - 12 && x < bar {
                    Color32::WHITE
                } else {
                    Color32::from_rgb((x * 255 / w) as u8, (y * 255 / h) as u8, (t * 255.0) as u8)
                };
                pixels.push(c);
            }
        }
        Some(ColorImage::new([w, h], pixels))
    }
}
