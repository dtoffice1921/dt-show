//! Runtime presentation state; never saved to the show file.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::model::{Cursor, Item, ItemKind, Rgb, TransitionKind};

/// A drawn stroke. Coordinates are normalized 0..1 over the 16:9 frame so it lands
/// in the same place on the small preview and the full-size audience screen.
#[derive(Debug, Clone)]
pub struct Stroke {
    pub points: Vec<egui::Pos2>,
    pub color: Rgb,
    /// Width in 1080p frame units.
    pub width: f32,
    pub highlighter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    None,
    Pen,
    Highlighter,
    Laser,
}

#[derive(Debug, Clone, Copy)]
pub struct ActiveTransition {
    pub from: Option<Cursor>,
    pub kind: TransitionKind,
    pub started: Instant,
    pub duration: Duration,
    /// +1 going forward, -1 going back (slide direction).
    pub direction: f32,
}

impl ActiveTransition {
    pub fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        let t =
            now.saturating_duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32();
        // ease-in-out
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

pub struct Live {
    /// Whether the audience window is open.
    pub presenting: bool,
    /// What is on screen. `None` = black (not started yet).
    pub current: Option<Cursor>,
    pub blackout: bool,
    /// When the current item went live; drives countdowns and auto-advance.
    pub item_started: Instant,
    pub show_started: Option<Instant>,
    pub transition: Option<ActiveTransition>,
    pub strokes: HashMap<(Uuid, usize), Vec<Stroke>>,
    pub drawing: Option<Stroke>,
    pub laser: Option<egui::Pos2>,
    pub tool: Tool,
    pub pen_color: Rgb,
    /// Message for the stage display, e.g. "2 minutes left".
    pub stage_message: String,
    /// Zoom of the live content (1.0 – `MAX_ZOOM`).
    pub zoom: f32,
    /// Content point (normalized) shown in the middle of the frame while zoomed.
    pub zoom_focus: egui::Pos2,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            presenting: false,
            current: None,
            blackout: false,
            item_started: Instant::now(),
            show_started: None,
            transition: None,
            strokes: HashMap::new(),
            drawing: None,
            laser: None,
            tool: Tool::None,
            pen_color: [230, 40, 40],
            stage_message: String::new(),
            zoom: 1.0,
            zoom_focus: egui::pos2(0.5, 0.5),
        }
    }
}

/// Largest zoom of the live content.
pub const MAX_ZOOM: f32 = 4.0;

/// Top-left corner of the zoomed content in frame fractions, and the clamped zoom.
/// The content is the frame scaled `zoom`× with `focus` (normalized content point)
/// in the middle, moved as needed so it always covers the frame.
pub fn content_min(zoom: f32, focus: egui::Pos2) -> (egui::Pos2, f32) {
    let zoom = if zoom.is_finite() {
        zoom.clamp(1.0, MAX_ZOOM)
    } else {
        1.0
    };
    let min = egui::pos2(0.5, 0.5) - focus.to_vec2() * zoom;
    (
        egui::pos2(min.x.clamp(1.0 - zoom, 0.0), min.y.clamp(1.0 - zoom, 0.0)),
        zoom,
    )
}

/// The focus that puts the content's top-left corner at `min` (clamped).
fn focus_for(min: egui::Pos2, zoom: f32) -> egui::Pos2 {
    let min = egui::pos2(min.x.clamp(1.0 - zoom, 0.0), min.y.clamp(1.0 - zoom, 0.0));
    ((egui::pos2(0.5, 0.5) - min) / zoom).to_pos2()
}

impl Live {
    /// Changes what is live, using the incoming item's transition.
    pub fn go_to(&mut self, items: &[Item], to: Option<Cursor>) {
        if to == self.current {
            return;
        }
        let from = self.current;
        let same_item = matches!((from, to), (Some(a), Some(b)) if a.index == b.index);
        let (kind, duration) = match to.and_then(|c| items.get(c.index)) {
            Some(item) => (item.transition.kind, item.transition.duration_secs),
            None => (TransitionKind::Fade, 0.5),
        };
        let direction = match (from, to) {
            (Some(a), Some(b)) if (b.index, b.step) < (a.index, a.step) => -1.0,
            _ => 1.0,
        };
        self.transition =
            (kind != TransitionKind::Cut && duration > 0.0).then(|| ActiveTransition {
                from,
                kind,
                started: Instant::now(),
                duration: Duration::from_secs_f32(duration.min(5.0)),
                direction,
            });
        self.current = to;
        if !same_item {
            self.item_started = Instant::now();
        }
        self.laser = None;
        self.drawing = None;
        self.reset_zoom();
    }

    pub fn reset_zoom(&mut self) {
        self.zoom = 1.0;
        self.zoom_focus = egui::pos2(0.5, 0.5);
    }

    /// Zooms by `factor`, keeping the content under `at` (normalized frame position,
    /// e.g. the pointer or the middle of a pinch) where it is.
    pub fn zoom_at(&mut self, factor: f32, at: egui::Pos2) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let (min, z0) = content_min(self.zoom, self.zoom_focus);
        let z1 = (z0 * factor).clamp(1.0, MAX_ZOOM);
        // The content point under `at`, and where the content must start to keep it there.
        let q = (at - min) / z0;
        let min1 = at - q * z1;
        self.zoom = z1;
        self.zoom_focus = focus_for(min1, z1);
    }

    /// Moves the zoomed content by `delta` (fractions of the frame; positive = the
    /// content follows a finger moving right/down).
    pub fn pan(&mut self, delta: egui::Vec2) {
        if self.zoom <= 1.0 {
            return;
        }
        let (min, z) = content_min(self.zoom, self.zoom_focus);
        self.zoom_focus = focus_for(min + delta, z);
    }

    pub fn item_elapsed(&self) -> Duration {
        self.item_started.elapsed()
    }

    /// Time left on the current item (countdown, auto-advancing image).
    pub fn remaining(&self, items: &[Item]) -> Option<Duration> {
        let item = items.get(self.current?.index)?;
        let total = match &item.kind {
            ItemKind::Countdown { seconds, .. } => Duration::from_secs(*seconds as u64),
            ItemKind::Image {
                auto_advance_secs: Some(s),
                ..
            } => Duration::from_secs_f32(s.max(0.0)),
            _ => return None,
        };
        Some(total.saturating_sub(self.item_elapsed()))
    }

    /// Whether the current item has run out and should advance.
    pub fn should_auto_advance(&self, items: &[Item]) -> bool {
        let Some(item) = self.current.and_then(|c| items.get(c.index)) else {
            return false;
        };
        let auto = match &item.kind {
            ItemKind::Countdown { auto_advance, .. } => *auto_advance,
            ItemKind::Image {
                auto_advance_secs, ..
            } => auto_advance_secs.is_some(),
            _ => false,
        };
        auto && self.remaining(items) == Some(Duration::ZERO)
    }

    pub fn strokes_key(&self, items: &[Item]) -> Option<(Uuid, usize)> {
        let c = self.current?;
        Some((items.get(c.index)?.id, c.step))
    }

    pub fn clear_drawings(&mut self, items: &[Item]) {
        if let Some(k) = self.strokes_key(items) {
            self.strokes.remove(&k);
        }
    }
}

pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Countdowns round up so "00:00" only shows once time is really up.
pub fn format_remaining(d: Duration) -> String {
    let ceil = Duration::from_secs(d.as_secs() + u64::from(d.subsec_nanos() > 0));
    format_duration(ceil)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(Duration::from_secs(65)), "01:05");
        assert_eq!(format_duration(Duration::from_secs(3725)), "1:02:05");
        assert_eq!(format_remaining(Duration::from_millis(299_100)), "05:00");
        assert_eq!(format_remaining(Duration::ZERO), "00:00");
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut live = Live::default();
        let at = egui::pos2(0.25, 0.75);
        live.zoom_at(2.0, at);
        assert_eq!(live.zoom, 2.0);
        let (min, z) = content_min(live.zoom, live.zoom_focus);
        // The content point that was under `at` (0.25, 0.75) is still there.
        let q = (at - min) / z;
        assert!((q - egui::vec2(0.25, 0.75)).length() < 1e-5, "{q:?}");
        // Zooming again elsewhere keeps that point too.
        let at2 = egui::pos2(0.6, 0.4);
        let before = (at2 - min) / z;
        live.zoom_at(1.5, at2);
        let (min, z) = content_min(live.zoom, live.zoom_focus);
        assert!((((at2 - min) / z) - before).length() < 1e-5);
        assert_eq!(live.zoom, 3.0);

        live.zoom_at(100.0, at);
        assert_eq!(live.zoom, MAX_ZOOM);
        live.zoom_at(0.0001, at);
        assert_eq!(live.zoom, 1.0);
        assert_eq!(
            content_min(live.zoom, live.zoom_focus).0,
            egui::pos2(0.0, 0.0)
        );
    }

    #[test]
    fn pan_moves_content_but_never_past_an_edge() {
        let mut live = Live::default();
        live.pan(egui::vec2(0.3, 0.0));
        assert_eq!(live.zoom_focus, egui::pos2(0.5, 0.5), "100% thì không kéo");
        live.zoom_at(2.0, egui::pos2(0.5, 0.5));
        live.pan(egui::vec2(0.2, -0.1));
        let (min, _) = content_min(live.zoom, live.zoom_focus);
        assert!((min - egui::pos2(-0.3, -0.6)).length() < 1e-5, "{min:?}");
        live.pan(egui::vec2(5.0, 5.0));
        assert_eq!(
            content_min(live.zoom, live.zoom_focus).0,
            egui::pos2(0.0, 0.0)
        );
        live.reset_zoom();
        assert_eq!(live.zoom, 1.0);
    }

    #[test]
    fn go_to_sets_transition_direction_and_resets_timer_only_on_new_item() {
        let items = vec![
            Item::new("a", ItemKind::pdf("a.pdf".into())),
            Item::new("b", ItemKind::default_text()),
        ];
        let mut live = Live::default();
        live.go_to(&items, Some(Cursor { index: 0, step: 0 }));
        let t0 = live.item_started;
        std::thread::sleep(Duration::from_millis(5));
        live.go_to(&items, Some(Cursor { index: 0, step: 1 }));
        assert_eq!(
            live.item_started, t0,
            "lật trang PDF không reset đồng hồ của mục"
        );
        live.go_to(&items, Some(Cursor { index: 1, step: 0 }));
        assert!(live.item_started > t0);
        live.go_to(&items, Some(Cursor { index: 0, step: 1 }));
        assert_eq!(live.transition.unwrap().direction, -1.0);
    }
}
