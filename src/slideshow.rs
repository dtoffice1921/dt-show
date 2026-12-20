//! Full-fidelity slide shows: PowerPoint or Keynote plays a deck itself, with its
//! animations, transitions, videos and sounds, and DT Show drives it.
//!
//! A PDF of the deck (`convert.rs`) still feeds the operator previews and the phone,
//! but while the app plays, the audience sees the app's own slide show. A worker
//! thread runs short AppleScripts through `osascript`: start at a slide, next,
//! previous, stop, and a poll of the slide being shown. The poll tells DT Show
//! which slide is up (clickers pressed while the app is in front included) and
//! when the show has ended, so the playlist can move on.
//!
//! Only macOS has the apps; elsewhere `app_for` is `None` and decks show as PDF.
//! `DT_SHOW_FAKE_SLIDESHOW=<slides>` pretends Keynote plays every deck, so the
//! operator UI can be developed and screenshotted on Linux.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::{DocKind, document_kind, extension_of};

/// The app that plays a deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    PowerPoint,
    Keynote,
}

impl App {
    pub fn name(self) -> &'static str {
        match self {
            App::PowerPoint => "PowerPoint",
            App::Keynote => "Keynote",
        }
    }

    #[cfg(target_os = "macos")]
    fn bundle_path(self) -> &'static str {
        match self {
            App::PowerPoint => "/Applications/Microsoft PowerPoint.app",
            App::Keynote => "/Applications/Keynote.app",
        }
    }
}

/// The app that would play `path`: PowerPoint for PowerPoint files when it is
/// installed, else Keynote (which opens PowerPoint files too). `None` for other
/// documents, on other platforms, or when neither app is installed.
pub fn app_for(path: &Path) -> Option<App> {
    let ext = extension_of(path);
    if document_kind(&ext) != Some(DocKind::Slides) {
        return None;
    }
    if fake_slides().is_some() {
        return Some(App::Keynote);
    }
    let candidates: &[App] = match ext.as_str() {
        "key" => &[App::Keynote],
        "odp" => &[],
        _ => &[App::PowerPoint, App::Keynote],
    };
    #[cfg(target_os = "macos")]
    {
        candidates
            .iter()
            .copied()
            .find(|a| Path::new(a.bundle_path()).exists())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = candidates;
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    /// Asked the app to start; waiting until it shows the first slide.
    Starting,
    Playing,
    /// The app's show ended by itself: past the last slide, or Esc in the app.
    Ended,
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub phase: Phase,
    /// The deck being played and the app playing it.
    pub deck: Option<(PathBuf, App)>,
    /// 1-based slide on screen, from the last poll.
    pub slide: Option<usize>,
}

enum Cmd {
    Start {
        path: PathBuf,
        app: App,
        slide: usize,
    },
    Next,
    Prev,
    Stop,
}

/// What the worker learns from one poll of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Poll {
    Playing(usize),
    /// No show running (never started, or ended).
    Stopped,
    /// PowerPoint's black "end of slide show" screen.
    Done,
}

fn parse_poll(out: &str) -> Option<Poll> {
    let out = out.trim();
    let mut words = out.split_whitespace();
    match words.next()? {
        "playing" => words.next()?.parse().ok().map(Poll::Playing),
        "stopped" => Some(Poll::Stopped),
        "done" => Some(Poll::Done),
        _ => None,
    }
}

/// Runs one script for an app; `Ok` holds what the script returned.
trait Runner: Send + 'static {
    fn run(&mut self, app: App, script: Script, args: &[String]) -> Result<String, String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Script {
    Start,
    Next,
    Prev,
    Stop,
    Poll,
}

/// Drives the app on a worker thread; the UI only sends commands and reads state.
pub struct Slideshow {
    tx: Sender<Cmd>,
    state: Arc<Mutex<State>>,
}

impl Slideshow {
    pub fn new(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint();
        match fake_slides() {
            Some(total) => Self::with_runner(FakeApp { total, slide: 0 }, wake),
            None => Self::with_runner(Osascript, wake),
        }
    }

    fn with_runner(runner: impl Runner, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        std::thread::Builder::new()
            .name("slideshow".into())
            .spawn(move || worker(rx, shared, runner, wake))
            .expect("spawn slideshow thread");
        Self { tx, state }
    }

    pub fn state(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Opens `path` in `app` and plays it from `slide` (1-based).
    pub fn start(&self, path: PathBuf, app: App, slide: usize) {
        if let Ok(mut s) = self.state.lock() {
            s.phase = Phase::Starting;
            s.deck = Some((path.clone(), app));
            s.slide = None;
        }
        let _ = self.tx.send(Cmd::Start { path, app, slide });
    }

    pub fn next(&self) {
        let _ = self.tx.send(Cmd::Next);
    }

    pub fn prev(&self) {
        let _ = self.tx.send(Cmd::Prev);
    }

    /// Ends the app's show (the app stays open) and forgets the deck.
    pub fn stop(&self) {
        if let Ok(mut s) = self.state.lock() {
            *s = State::default();
        }
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// How long the app may take to open the deck and show its first slide.
const START_TIMEOUT: Duration = Duration::from_secs(45);
const POLL_EVERY: Duration = Duration::from_millis(350);

fn worker(
    rx: Receiver<Cmd>,
    state: Arc<Mutex<State>>,
    mut runner: impl Runner,
    wake: impl Fn() + Send + 'static,
) {
    let set = |f: &dyn Fn(&mut State)| {
        if let Ok(mut s) = state.lock() {
            f(&mut s);
        }
        wake();
    };
    // The app of the last deck started (Stop always reaches it), and whether the
    // show is worth polling.
    let mut app_of_deck: Option<App> = None;
    let mut polling = false;
    let mut started_at = Instant::now();
    loop {
        let wait = if polling {
            POLL_EVERY
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(wait) {
            Ok(Cmd::Start { path, app, slide }) => {
                let args = [path.to_string_lossy().into_owned(), slide.to_string()];
                app_of_deck = Some(app);
                match runner.run(app, Script::Start, &args) {
                    Ok(_) => {
                        polling = true;
                        started_at = Instant::now();
                    }
                    Err(e) => {
                        polling = false;
                        set(&|s| s.phase = Phase::Failed(e.clone()));
                    }
                }
            }
            Ok(cmd @ (Cmd::Next | Cmd::Prev)) => {
                if polling && let Some(app) = app_of_deck {
                    let script = if matches!(cmd, Cmd::Next) {
                        Script::Next
                    } else {
                        Script::Prev
                    };
                    if let Err(e) = runner.run(app, script, &[]) {
                        log::warn!("{}: {e}", app.name());
                    }
                }
            }
            Ok(Cmd::Stop) => {
                polling = false;
                if let Some(app) = app_of_deck.take()
                    && let Err(e) = runner.run(app, Script::Stop, &[])
                {
                    log::warn!("{}: {e}", app.name());
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(app) = app_of_deck.filter(|_| polling) else {
            continue;
        };
        let poll = runner
            .run(app, Script::Poll, &[])
            .ok()
            .and_then(|out| parse_poll(&out));
        let phase = state.lock().map(|s| s.phase.clone()).unwrap_or_default();
        match (phase, poll) {
            (Phase::Starting | Phase::Playing, Some(Poll::Playing(n))) => {
                let changed = state
                    .lock()
                    .map(|s| s.phase != Phase::Playing || s.slide != Some(n))
                    .unwrap_or(false);
                if changed {
                    set(&|s| {
                        s.phase = Phase::Playing;
                        s.slide = Some(n);
                    });
                }
            }
            (Phase::Playing, Some(Poll::Stopped | Poll::Done)) => {
                if matches!(poll, Some(Poll::Done)) {
                    // Leave PowerPoint's black end screen for DT Show's next item.
                    let _ = runner.run(app, Script::Stop, &[]);
                }
                polling = false;
                set(&|s| s.phase = Phase::Ended);
            }
            (Phase::Starting, _) if started_at.elapsed() > START_TIMEOUT => {
                polling = false;
                set(&|s| {
                    s.phase = Phase::Failed(format!(
                        "{} không bắt đầu trình chiếu sau {} giây",
                        app.name(),
                        START_TIMEOUT.as_secs()
                    ))
                });
            }
            // Stopped from the UI meanwhile: the state was reset already.
            (Phase::Idle, _) => polling = false,
            _ => {}
        }
    }
}

/// The scripts. Arguments arrive through `on run argv`, so paths need no quoting.
/// `application "…" is running` never launches the app, so polls stay harmless.
fn source(app: App, script: Script) -> &'static str {
    match (app, script) {
        (App::Keynote, Script::Start) => {
            r#"on run argv
    set f to POSIX file (item 1 of argv)
    set n to (item 2 of argv) as integer
    tell application "Keynote"
        activate
        set d to open f
        set total to count of slides of d
        if n > total then set n to total
        if n < 1 then set n to 1
        start d from (slide n of d)
    end tell
end run"#
        }
        (App::Keynote, Script::Next) => r#"tell application "Keynote" to show next"#,
        (App::Keynote, Script::Prev) => r#"tell application "Keynote" to show previous"#,
        (App::Keynote, Script::Stop) => {
            r#"if application "Keynote" is running then
    tell application "Keynote"
        if playing then stop front document
    end tell
end if"#
        }
        (App::Keynote, Script::Poll) => {
            r#"if application "Keynote" is running then
    tell application "Keynote"
        if playing then return "playing " & (slide number of current slide of front document)
    end tell
end if
return "stopped""#
        }
        (App::PowerPoint, Script::Start) => {
            r#"on run argv
    set p to item 1 of argv
    set n to (item 2 of argv) as integer
    tell application "Microsoft PowerPoint"
        activate
        open (POSIX file p)
        set pres to active presentation
        set total to count of slides of pres
        if n > total then set n to total
        if n < 1 then set n to 1
        set ss to slide show settings of pres
        try
            set range type of ss to slide show range
            set starting slide of ss to n
            set ending slide of ss to total
        end try
        run slide show ss
    end tell
end run"#
        }
        (App::PowerPoint, Script::Next) => {
            r#"tell application "Microsoft PowerPoint" to go to next slide (slide show view of slide show window 1)"#
        }
        (App::PowerPoint, Script::Prev) => {
            r#"tell application "Microsoft PowerPoint" to go to previous slide (slide show view of slide show window 1)"#
        }
        (App::PowerPoint, Script::Stop) => {
            r#"if application "Microsoft PowerPoint" is running then
    tell application "Microsoft PowerPoint"
        if (count of slide show windows) > 0 then exit slide show (slide show view of slide show window 1)
    end tell
end if"#
        }
        (App::PowerPoint, Script::Poll) => {
            r#"if application "Microsoft PowerPoint" is running then
    tell application "Microsoft PowerPoint"
        if (count of slide show windows) is 0 then return "stopped"
        set v to slide show view of slide show window 1
        try
            if slide state of v is slide show state done then return "done"
            return "playing " & (slide index of slide of v)
        on error
            return "done"
        end try
    end tell
end if
return "stopped""#
        }
    }
}

fn fake_slides() -> Option<usize> {
    std::env::var("DT_SHOW_FAKE_SLIDESHOW")
        .ok()?
        .parse()
        .ok()
        .filter(|&n| n > 0)
}

/// A pretend app for `DT_SHOW_FAKE_SLIDESHOW`: slides 1..=total, then the end.
struct FakeApp {
    total: usize,
    /// 0 when not playing, `total + 1` past the end.
    slide: usize,
}

impl Runner for FakeApp {
    fn run(&mut self, _app: App, script: Script, args: &[String]) -> Result<String, String> {
        match script {
            Script::Start => {
                std::thread::sleep(Duration::from_millis(600));
                let n: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(1);
                self.slide = n.clamp(1, self.total);
            }
            Script::Next if self.slide > 0 => self.slide += 1,
            Script::Prev if self.slide > 1 => self.slide -= 1,
            Script::Stop => self.slide = 0,
            Script::Poll => {
                return Ok(match self.slide {
                    0 => "stopped".into(),
                    n if n > self.total => {
                        self.slide = 0;
                        "stopped".into()
                    }
                    n => format!("playing {n}"),
                });
            }
            _ => {}
        }
        Ok(String::new())
    }
}

struct Osascript;

impl Runner for Osascript {
    fn run(&mut self, app: App, script: Script, args: &[String]) -> Result<String, String> {
        let timeout = if script == Script::Start {
            START_TIMEOUT
        } else {
            Duration::from_secs(10)
        };
        let mut child = std::process::Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(source(app, script))
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("không chạy được osascript: {e}"))?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{} không trả lời", app.name()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(e.to_string()),
            }
        };
        let read = |r: Option<&mut dyn std::io::Read>| {
            let mut s = String::new();
            if let Some(r) = r {
                let _ = r.read_to_string(&mut s);
            }
            s
        };
        let out = read(child.stdout.as_mut().map(|r| r as &mut dyn std::io::Read));
        let err = read(child.stderr.as_mut().map(|r| r as &mut dyn std::io::Read));
        if status.success() {
            Ok(out)
        } else if err.contains("-1743") {
            Err(format!(
                "Chưa được phép điều khiển {0}. Mở Cài đặt hệ thống › Quyền riêng tư & Bảo mật › \
                 Tự động hoá, bật {0} cho DT Show.",
                app.name()
            ))
        } else {
            Err(format!("{}: {}", app.name(), err.trim()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn poll_output_is_parsed() {
        assert_eq!(parse_poll("playing 3\n"), Some(Poll::Playing(3)));
        assert_eq!(parse_poll("stopped"), Some(Poll::Stopped));
        assert_eq!(parse_poll("done\n"), Some(Poll::Done));
        assert_eq!(parse_poll("playing"), None);
        assert_eq!(parse_poll(""), None);
    }

    #[test]
    fn only_decks_have_a_player_and_never_off_the_mac() {
        assert_eq!(app_for(Path::new("a.docx")), None);
        assert_eq!(app_for(Path::new("a.pdf")), None);
        if !cfg!(target_os = "macos") {
            assert_eq!(app_for(Path::new("a.pptx")), None);
        }
    }

    type Calls = Arc<Mutex<Vec<(Script, Vec<String>)>>>;

    /// Answers polls from a script and records every call.
    struct Fake {
        polls: Arc<Mutex<VecDeque<&'static str>>>,
        calls: Calls,
    }

    impl Runner for Fake {
        fn run(&mut self, _app: App, script: Script, args: &[String]) -> Result<String, String> {
            self.calls.lock().unwrap().push((script, args.to_vec()));
            if script == Script::Poll {
                let mut p = self.polls.lock().unwrap();
                let next = if p.len() > 1 {
                    p.pop_front().unwrap()
                } else {
                    p.front().copied().unwrap_or("stopped")
                };
                return Ok(next.into());
            }
            Ok(String::new())
        }
    }

    fn wait_for(show: &Slideshow, what: impl Fn(&State) -> bool) -> State {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let s = show.state();
            if what(&s) || Instant::now() > until {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_deck_plays_follows_the_slides_and_ends() {
        let polls = Arc::new(Mutex::new(VecDeque::from([
            "stopped", // the app is still opening the deck
            "playing 2",
            "playing 3",
            "done",
        ])));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let show = Slideshow::with_runner(
            Fake {
                polls: polls.clone(),
                calls: calls.clone(),
            },
            || {},
        );
        show.start("/tmp/deck.pptx".into(), App::PowerPoint, 2);
        let s = wait_for(&show, |s| s.slide == Some(2));
        assert_eq!(s.phase, Phase::Playing, "đang chiếu sau khi app hiện slide");
        show.next();
        let s = wait_for(&show, |s| s.phase == Phase::Ended);
        assert_eq!(s.phase, Phase::Ended, "hết bài thì báo kết thúc");
        assert_eq!(s.slide, Some(3));
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls[0],
            (Script::Start, vec!["/tmp/deck.pptx".into(), "2".into()])
        );
        assert!(calls.iter().any(|c| c.0 == Script::Next));
        assert_eq!(
            calls.last().map(|c| c.0),
            Some(Script::Stop),
            "rời màn hình kết thúc đen của PowerPoint"
        );
    }

    #[test]
    fn stopping_from_dt_show_is_not_an_end() {
        let polls = Arc::new(Mutex::new(VecDeque::from(["playing 1"])));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let show = Slideshow::with_runner(
            Fake {
                polls,
                calls: calls.clone(),
            },
            || {},
        );
        show.start("/tmp/deck.key".into(), App::Keynote, 1);
        wait_for(&show, |s| s.phase == Phase::Playing);
        show.stop();
        std::thread::sleep(Duration::from_millis(800));
        let s = show.state();
        assert_eq!(s.phase, Phase::Idle);
        assert!(calls.lock().unwrap().iter().any(|c| c.0 == Script::Stop));
    }
}
