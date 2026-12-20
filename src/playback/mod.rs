//! Live video and audio.
//!
//! There are two slots. `main` plays the live item when it is a video, or audio that
//! belongs to that item only; it starts when the item goes live and stops when the
//! show moves on. `music` holds a background track (walk-in, break music, or music
//! attached to a slide): it keeps playing across items until it is stopped or
//! another track starts, and it ducks while a video with sound plays. Music attached
//! with "keep playing" off fades out when the show leaves its item.
//!
//! Decoding is the OS's job (AVFoundation on macOS, hardware accelerated); this module
//! only decides what plays, and uploads new video frames to one texture per session
//! that the audience screen and the operator preview both draw.

#[cfg(target_os = "macos")]
mod avf;
mod fake;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{ColorImage, TextureHandle, TextureOptions};
use uuid::Uuid;

use crate::live::Live;
use crate::model::{ItemKind, Show};

#[cfg(not(target_os = "macos"))]
pub const UNSUPPORTED: &str = "Bản này chưa phát được video và nhạc (chỉ có trên macOS)";

/// Fade used when sessions stop, start ducking or come back.
#[cfg(not(test))]
const FADE: Duration = Duration::from_millis(600);
#[cfg(test)]
const FADE: Duration = Duration::from_millis(1);

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum Status {
    Loading,
    Ready,
    Failed(String),
}

/// One opened media file. Implementations: AVFoundation (macOS) and a synthetic
/// player for development builds and tests.
pub trait Player {
    fn status(&self) -> Status;
    fn play(&mut self);
    fn pause(&mut self);
    /// Seconds from the start.
    fn position(&self) -> f64;
    fn duration(&self) -> Option<f64>;
    fn seek(&mut self, secs: f64);
    /// Linear gain, 0.0 – 1.0.
    fn set_volume(&mut self, volume: f32);
    /// Playback reached the end and stopped there.
    fn at_end(&self) -> bool;
    /// The newest video frame, if one arrived since the last call.
    fn take_frame(&mut self) -> Option<ColorImage>;
}

pub type Opener = Box<dyn Fn(&Path, bool) -> Result<Box<dyn Player>, String>>;

/// Development builds without AVFoundation can fake playback (`DT_SHOW_FAKE_MEDIA=1`).
#[cfg(not(target_os = "macos"))]
pub fn fake_media_enabled() -> bool {
    fake::enabled()
}

/// The real player for this platform.
pub fn system_opener() -> Opener {
    Box::new(
        |path: &Path, video: bool| -> Result<Box<dyn Player>, String> {
            if !path.is_file() {
                return Err(format!("không tìm thấy tệp {}", path.display()));
            }
            if fake::enabled() {
                return Ok(Box::new(fake::FakePlayer::new(video)));
            }
            #[cfg(target_os = "macos")]
            {
                avf::AvPlayer::open(path, video).map(|p| Box::new(p) as Box<dyn Player>)
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = video;
                Err(UNSUPPORTED.into())
            }
        },
    )
}

/// Linear gain ramp.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    value: f32,
    target: f32,
}

impl Ramp {
    fn step(&mut self, dt: f32) {
        let max = dt / FADE.as_secs_f32();
        self.value += (self.target - self.value).clamp(-max, max);
    }
    fn moving(&self) -> bool {
        self.value != self.target
    }
}

struct Session {
    item: Uuid,
    path: PathBuf,
    /// `Live::item_started` of the take that opened it; a new take restarts the file.
    take: Instant,
    player: Box<dyn Player>,
    video: bool,
    frame: Option<TextureHandle>,
    volume: f32,
    looping: bool,
    gain: Ramp,
    /// Operator pressed pause.
    paused: bool,
    /// Paused because the screen is blacked out.
    held: bool,
    finished: bool,
    applied_volume: f32,
    playing: bool,
}

impl Session {
    fn open(
        opener: &Opener,
        item: Uuid,
        path: &Path,
        video: bool,
        take: Instant,
        fade_in: bool,
    ) -> Result<Self, String> {
        let mut player = opener(path, video)?;
        player.play();
        Ok(Self {
            item,
            path: path.to_path_buf(),
            take,
            player,
            video,
            frame: None,
            volume: 1.0,
            looping: false,
            gain: Ramp {
                value: if fade_in { 0.0 } else { 1.0 },
                target: 1.0,
            },
            paused: false,
            held: false,
            finished: false,
            applied_volume: -1.0,
            playing: true,
        })
    }

    fn update(&mut self, ctx: &egui::Context, dt: f32) {
        self.gain.step(dt);
        let volume = (self.volume * self.gain.value).clamp(0.0, 1.0);
        if (volume - self.applied_volume).abs() > 0.001 {
            self.player.set_volume(volume);
            self.applied_volume = volume;
        }
        let want_play = !self.paused && !self.held && !self.finished;
        if want_play != self.playing {
            if want_play {
                self.player.play();
            } else {
                self.player.pause();
            }
            self.playing = want_play;
        }
        if self.playing && self.player.at_end() {
            if self.looping {
                self.player.seek(0.0);
                self.player.play();
            } else {
                self.finished = true;
                self.playing = false;
                self.player.pause();
            }
        }
        if self.video
            && let Some(image) = self.player.take_frame()
        {
            match &mut self.frame {
                Some(tex) => tex.set(image, TextureOptions::LINEAR),
                None => self.frame = Some(ctx.load_texture("video", image, TextureOptions::LINEAR)),
            }
        }
    }

    fn info(&self) -> SessionInfo {
        SessionInfo {
            item: self.item,
            position: self.player.position(),
            duration: self.player.duration(),
            paused: self.paused,
            finished: self.finished,
            status: self.player.status(),
        }
    }

    fn remaining(&self) -> Option<Duration> {
        let left = self.player.duration()? - self.player.position();
        (!self.looping).then(|| Duration::from_secs_f64(left.max(0.0)))
    }
}

/// What the operator UI and the stage display show about a session.
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub item: Uuid,
    pub position: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    pub finished: bool,
    pub status: Status,
}

pub struct Playback {
    opener: Opener,
    main: Option<Session>,
    music: Option<Session>,
    /// Sessions fading out after they were replaced or stopped.
    leaving: Vec<Session>,
    /// Last frame of the previous video, drawn while a transition fades it out.
    last_frame: Option<(Uuid, TextureHandle)>,
    /// Files that failed to open, so a broken file is not retried every frame.
    failed: Option<(Uuid, Instant, String)>,
    /// The take of a background item that last started the music slot.
    music_take: Option<(Uuid, Instant)>,
    last_update: Option<Instant>,
}

impl Default for Playback {
    fn default() -> Self {
        Self::new()
    }
}

impl Playback {
    pub fn new() -> Self {
        Self::with_opener(system_opener())
    }

    pub fn with_opener(opener: Opener) -> Self {
        Self {
            opener,
            main: None,
            music: None,
            leaving: Vec::new(),
            last_frame: None,
            failed: None,
            music_take: None,
            last_update: None,
        }
    }

    /// Starts and stops sessions to match what is live, applies fades, uploads frames.
    /// Call once per frame, before painting.
    pub fn sync(&mut self, ctx: &egui::Context, show: &Show, live: &Live) {
        let now = Instant::now();
        let dt = self
            .last_update
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.25));
        self.last_update = Some(now);

        let live_item = live
            .presenting
            .then_some(live.current)
            .flatten()
            .and_then(|c| show.items.get(c.index));

        // ── main slot: the live item's own video or audio ──
        let wanted = live_item.and_then(|item| match &item.kind {
            ItemKind::Video {
                path,
                volume,
                looping,
                ..
            } => Some((item.id, path, true, *volume, *looping)),
            ItemKind::Audio {
                path,
                volume,
                looping,
                background: false,
                ..
            } => Some((item.id, path, false, *volume, *looping)),
            _ => None,
        });
        match wanted {
            Some((id, path, video, volume, looping)) => {
                let same_take = self.main.as_ref().is_some_and(|s| {
                    s.item == id && s.take == live.item_started && s.path == *path
                });
                if !same_take {
                    self.retire_main();
                    let failed_before = self
                        .failed
                        .as_ref()
                        .is_some_and(|(f, take, _)| *f == id && *take == live.item_started);
                    if !failed_before {
                        match Session::open(&self.opener, id, path, video, live.item_started, false)
                        {
                            Ok(s) => self.main = Some(s),
                            Err(e) => {
                                log::warn!("không phát được {}: {e}", path.display());
                                self.failed = Some((id, live.item_started, e));
                            }
                        }
                    }
                }
                if let Some(s) = &mut self.main {
                    s.volume = volume;
                    s.looping = looping;
                    s.held = live.blackout;
                }
            }
            None => self.retire_main(),
        }

        // ── music slot: a track starts once per take of its item, so stopping it
        // while the item is still live does not restart it ──
        if let Some(item) = live_item
            && let Some((path, _, _)) = item.music_track()
            && self.music_take != Some((item.id, live.item_started))
        {
            self.music_take = Some((item.id, live.item_started));
            let playing = self
                .music
                .as_ref()
                .is_some_and(|m| m.item == item.id && m.path == path);
            if !playing && let Err(e) = self.start_music_inner(item.id, path, live.item_started) {
                log::warn!("không phát được {}: {e}", path.display());
                self.failed = Some((item.id, live.item_started, e));
            }
        }
        if let Some(m) = &self.music {
            let owner = show.items.iter().find(|i| i.id == m.item);
            let track = owner.and_then(|i| i.music_track());
            // Attached music that should not outlive its item.
            let left_behind = owner
                .and_then(|i| i.music.as_ref())
                .is_some_and(|a| !a.keep_playing)
                && live_item.is_none_or(|i| i.id != m.item);
            match track {
                Some((path, volume, looping)) if path == m.path && !left_behind => {
                    let main_audible = self
                        .main
                        .as_ref()
                        .is_some_and(|s| s.playing && s.volume > 0.0);
                    if let Some(m) = &mut self.music {
                        m.volume = volume;
                        m.looping = looping;
                        // Duck under a live video or sound that is actually playing.
                        m.gain.target = if main_audible { 0.0 } else { 1.0 };
                    }
                }
                // Deleted item, music removed or replaced, or left behind.
                _ => self.stop_music(),
            }
        }

        if let Some(s) = &mut self.main {
            s.update(ctx, dt);
        }
        if let Some(m) = &mut self.music {
            m.update(ctx, dt);
            if m.finished {
                self.music = None;
            }
        }
        for s in &mut self.leaving {
            s.gain.target = 0.0;
            s.update(ctx, dt);
        }
        self.leaving.retain_mut(|s| {
            let done = s.gain.value <= 0.0;
            if done {
                s.player.pause();
            }
            !done
        });

        // Video frames need a repaint per display refresh; audio only moves the clock.
        let video_playing = self.main.as_ref().is_some_and(|s| s.video && s.playing);
        let fading =
            !self.leaving.is_empty() || self.music.as_ref().is_some_and(|m| m.gain.moving());
        if video_playing || fading {
            ctx.request_repaint();
        } else if self.main.is_some() || self.music.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn retire_main(&mut self) {
        if let Some(mut s) = self.main.take() {
            if let Some(frame) = s.frame.take() {
                self.last_frame = Some((s.item, frame));
            }
            // The picture freezes on its last frame; the sound fades instead of cutting.
            s.video = false;
            if s.playing {
                s.gain.target = 0.0;
                self.leaving.push(s);
            } else {
                s.player.pause();
            }
        }
    }

    fn start_music_inner(&mut self, item: Uuid, path: &Path, take: Instant) -> Result<(), String> {
        let fade_in = self.music.is_some();
        let session = Session::open(&self.opener, item, path, false, take, fade_in)?;
        if let Some(mut old) = self.music.replace(session) {
            old.gain.target = 0.0;
            self.leaving.push(old);
        }
        Ok(())
    }

    /// Starts a background track without changing what is on screen (walk-in music
    /// before the show starts).
    pub fn start_music(&mut self, item: Uuid, path: &Path) -> Result<(), String> {
        self.start_music_inner(item, path, Instant::now())
    }

    pub fn stop_music(&mut self) {
        if let Some(mut m) = self.music.take() {
            m.gain.target = 0.0;
            self.leaving.push(m);
        }
    }

    pub fn toggle_pause_music(&mut self) {
        if let Some(m) = &mut self.music {
            m.paused = !m.paused;
        }
    }

    pub fn toggle_pause_main(&mut self) {
        if let Some(s) = &mut self.main {
            if s.finished {
                s.finished = false;
                s.player.seek(0.0);
            } else {
                s.paused = !s.paused;
            }
        }
    }

    pub fn seek_main(&mut self, secs: f64) {
        if let Some(s) = &mut self.main {
            s.finished = false;
            s.player.seek(secs.max(0.0));
        }
    }

    /// Stops everything at once (new or opened show).
    pub fn stop_all(&mut self) {
        for mut s in [self.main.take(), self.music.take()].into_iter().flatten() {
            s.player.pause();
        }
        self.leaving.clear();
        self.last_frame = None;
        self.failed = None;
    }

    pub fn main_info(&self) -> Option<SessionInfo> {
        self.main.as_ref().map(Session::info)
    }

    pub fn music_info(&self) -> Option<SessionInfo> {
        self.music.as_ref().map(Session::info)
    }

    /// Why the live item's media could not start.
    pub fn error(&self, item: Uuid) -> Option<&str> {
        self.failed
            .as_ref()
            .filter(|(id, _, _)| *id == item)
            .map(|(_, _, e)| e.as_str())
            .or_else(|| match &self.main {
                Some(s) if s.item == item => match &s.player.status() {
                    Status::Failed(_) => Some("không phát được tệp này"),
                    _ => None,
                },
                _ => None,
            })
    }

    /// Time left on the live item's media (not for loops).
    pub fn remaining(&self, item: Uuid) -> Option<Duration> {
        self.main
            .as_ref()
            .filter(|s| s.item == item)
            .and_then(Session::remaining)
    }

    /// The live item's media played to the end.
    pub fn finished(&self, item: Uuid) -> bool {
        self.main
            .as_ref()
            .is_some_and(|s| s.item == item && s.finished)
    }

    /// Current video frame of an item: the playing one, or the last frame of the
    /// video that just went off air (for the outgoing half of a transition).
    pub fn frame(&self, item: Uuid) -> Option<&TextureHandle> {
        match &self.main {
            Some(s) if s.item == item && s.frame.is_some() => s.frame.as_ref(),
            _ => self
                .last_frame
                .as_ref()
                .filter(|(id, _)| *id == item)
                .map(|(_, t)| t),
        }
    }
}

#[cfg(test)]
mod tests;
