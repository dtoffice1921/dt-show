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
    /// Zoom of the live content (1.0 – 3.0) around `zoom_center`.
    pub zoom: f32,
    pub zoom_center: egui::Pos2,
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
            zoom_center: egui::pos2(0.5, 0.5),
        }
    }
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
        self.zoom = 1.0;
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
    fn go_to_sets_transition_direction_and_resets_timer_only_on_new_item() {
        let items = vec![
            Item::new(
                "a",
                ItemKind::Pdf {
                    path: "a.pdf".into(),
                },
            ),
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
