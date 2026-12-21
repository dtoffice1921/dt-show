//! Full-fidelity slide shows: DT Office, PowerPoint or Keynote plays a deck itself,
//! with its animations, transitions, videos and sounds, and DT Show drives it.
//!
//! A PDF of the deck (`convert.rs`) still feeds the operator previews and the phone,
//! but while the app plays, the audience sees the app's own slide show. A worker
//! thread runs short AppleScripts through `osascript`: start at a slide, next,
//! previous, stop, and a poll of the slide being shown. The poll tells DT Show
//! which slide is up (clickers pressed while the app is in front included) and
//! when the show has ended, so the playlist can move on.
//!
//! DT Office is driven through its control socket instead of AppleScript
//! (`dtoffice::ShowLink`): it plays in a window or full screen on the chosen
//! display, opens without taking the front, and leaves no document behind.
//!
//! Only macOS has the apps; elsewhere `app_for` is `None` and decks show as PDF
//! (unless `DT_SHOW_DTOFFICE_CONTROL` names a running DT Office development build).
//! Which app plays a deck is the item's choice (`DeckPlayer`); `Auto` follows the
//! Mac's default app for the file. Where the show goes follows DT Show's output:
//! PowerPoint plays in a window over DT Show's audience window ("Cửa sổ ứng
//! dụng"), or full screen on the chosen display. Keynote's scripting has no
//! window mode and no display choice; it always plays full screen.
//!
//! `DT_SHOW_FAKE_SLIDESHOW=<slides>` pretends PowerPoint (or Keynote, when the item
//! asks for it) plays every deck, so the operator UI can be developed and
//! screenshotted on Linux.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::{DeckPlayer, DocKind, document_kind, extension_of};

/// The app that plays a deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    PowerPoint,
    Keynote,
    DtOffice,
}

impl App {
    pub fn name(self) -> &'static str {
        match self {
            App::PowerPoint => "PowerPoint",
            App::Keynote => "Keynote",
            App::DtOffice => "DT Office",
        }
    }

    pub fn bundle_id(self) -> &'static str {
        match self {
            App::PowerPoint => "com.microsoft.Powerpoint",
            App::Keynote => "com.apple.iWork.Keynote",
            App::DtOffice => crate::dtoffice::BUNDLE_ID,
        }
    }

    /// The app's name on disk and in AppleScript.
    pub fn app_name(self) -> &'static str {
        match self {
            App::PowerPoint => "Microsoft PowerPoint",
            App::Keynote => "Keynote",
            App::DtOffice => crate::dtoffice::NAMES[0],
        }
    }

    fn installed(self) -> bool {
        match self {
            App::DtOffice => crate::dtoffice::can_present(),
            _ => crate::platform::app_installed(self.bundle_id(), self.app_name()),
        }
    }

    /// Whether the app can play in a window instead of full screen.
    pub fn plays_in_window(self) -> bool {
        self != App::Keynote
    }
}

/// Decks DT Office opens itself (its Slides editor: `.pptx`, `.odp`).
fn dt_office_reads(ext: &str) -> bool {
    matches!(ext, "pptx" | "odp")
}

/// Where the deck's show goes, in points from the top left of the main screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// A window over this rectangle (DT Show's audience window).
    Window(egui::Rect),
    /// Full screen on the display with this rectangle.
    Screen(egui::Rect),
}

impl Placement {
    /// Script arguments after the path and slide: mode, x, y, width, height.
    fn args(self) -> [String; 5] {
        let (mode, r) = match self {
            Placement::Window(r) => ("window", r),
            Placement::Screen(r) => ("screen", r),
        };
        [
            mode.to_string(),
            format!("{:.0}", r.min.x),
            format!("{:.0}", r.min.y),
            format!("{:.0}", r.width()),
            format!("{:.0}", r.height()),
        ]
    }
}

/// The app that plays `path` for the item's `choice`, if it is installed. `Auto`
/// tries DT Office first (no AppleScript, a window or any screen, nothing left
/// open), then the Mac's default app for the file, then PowerPoint, then Keynote
/// (which opens PowerPoint files too). `None` for other documents, on other
/// platforms, or when no suitable app is installed.
pub fn app_for(path: &Path, choice: DeckPlayer) -> Option<App> {
    let ext = extension_of(path);
    if document_kind(&ext) != Some(DocKind::Slides) {
        return None;
    }
    if fake_slides().is_some() {
        return Some(match choice {
            DeckPlayer::Keynote => App::Keynote,
            DeckPlayer::DtOffice => App::DtOffice,
            _ => App::PowerPoint,
        });
    }
    if !cfg!(target_os = "macos") && !crate::dtoffice::can_present() {
        return None;
    }
    let candidates = match (ext.as_str(), choice) {
        ("key", _) => vec![App::Keynote],
        (_, DeckPlayer::PowerPoint) => vec![App::PowerPoint],
        (_, DeckPlayer::Keynote) => vec![App::Keynote],
        (_, DeckPlayer::DtOffice) => vec![App::DtOffice],
        (_, DeckPlayer::Auto) => {
            let mut list = vec![App::PowerPoint, App::Keynote];
            list.sort_by_key(|a| {
                !crate::platform::is_default_app(path, a.bundle_id(), a.app_name())
            });
            list.insert(0, App::DtOffice);
            list
        }
    };
    candidates
        .into_iter()
        // PowerPoint and Keynote do not take OpenDocument decks
        .filter(|a| match a {
            App::DtOffice => dt_office_reads(&ext),
            _ => ext != "odp",
        })
        .find(|a| a.installed())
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
        place: Placement,
    },
    Next,
    Prev,
    Stop,
    /// Stop, then end the worker; answers once done (DT Show is quitting).
    Shutdown(Sender<()>),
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
    /// Opens the deck; answers its name and whether it was opened and the app
    /// launched for it (lines of `Deck::parse`).
    Open,
    /// PowerPoint only: show type and screen. Optional: terms PowerPoint may not
    /// know live here, apart from the scripts the show needs.
    Prepare,
    /// Starts the show at a slide, with the terms that have always worked.
    Run,
    /// PowerPoint only, window mode: sizes the show window. Optional too.
    Place,
    Next,
    Prev,
    /// Ends the show (terms that have always worked).
    Stop,
    /// Closes the deck if DT Show opened it, and quits the app if DT Show
    /// launched it and nothing else is open. Optional.
    Close,
    Poll,
}

/// A deck the app has open for DT Show.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Deck {
    app: App,
    name: String,
    opened: bool,
    launched: bool,
}

impl Deck {
    fn parse(app: App, out: &str) -> Deck {
        let mut lines = out.lines().map(str::trim);
        let name = lines.next().unwrap_or_default().to_string();
        let mut flag = || lines.next() == Some("true");
        let opened = flag();
        let launched = flag();
        Deck {
            app,
            name,
            opened,
            launched,
        }
    }

    fn stop_args(&self) -> [String; 3] {
        [
            self.name.clone(),
            self.opened.to_string(),
            self.launched.to_string(),
        ]
    }
}

/// Ends the deck's show and closes what DT Show opened for it.
fn close_deck(runner: &mut impl Runner, deck: &mut Option<Deck>) {
    let Some(d) = deck.take() else { return };
    if let Err(e) = runner.run(d.app, Script::Stop, &[]) {
        log::warn!("{}: {e}", d.app.name());
    }
    if (d.opened || d.launched)
        && let Err(e) = runner.run(d.app, Script::Close, &d.stop_args())
    {
        log::warn!("{}: không đóng được {}: {e}", d.app.name(), d.name);
    }
}

/// Opens and starts a deck. The optional PowerPoint steps only log on failure, so
/// a term this PowerPoint does not know never stops the show itself.
fn start_deck(
    runner: &mut impl Runner,
    app: App,
    path: &Path,
    slide: usize,
    place: Placement,
) -> Result<Deck, (Option<Deck>, String)> {
    let out = runner
        .run(app, Script::Open, &[path.to_string_lossy().into_owned()])
        .map_err(|e| (None, e))?;
    let deck = Deck::parse(app, &out);
    let with_place = |first: &str| {
        let mut args = vec![first.to_string()];
        args.extend(place.args());
        args
    };
    if app == App::PowerPoint
        && let Err(e) = runner.run(app, Script::Prepare, &with_place(&deck.name))
    {
        log::warn!("PowerPoint: không chọn được màn hình/kiểu chiếu: {e}");
    }
    // name, slide, then the placement (DT Office plays there; the scripts ignore it)
    let mut run_args = vec![deck.name.clone(), slide.to_string()];
    run_args.extend(place.args());
    runner
        .run(app, Script::Run, &run_args)
        .map_err(|e| (Some(deck.clone()), e))?;
    if app == App::PowerPoint
        && matches!(place, Placement::Window(_))
        && let Err(e) = runner.run(app, Script::Place, &with_place(&deck.name))
    {
        log::warn!("PowerPoint: không đặt được cửa sổ trình chiếu: {e}");
    }
    Ok(deck)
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
            None => Self::with_runner(Apps::default(), wake),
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

    /// Opens `path` in `app` and plays it from `slide` (1-based) at `place`.
    pub fn start(&self, path: PathBuf, app: App, slide: usize, place: Placement) {
        if let Ok(mut s) = self.state.lock() {
            s.phase = Phase::Starting;
            s.deck = Some((path.clone(), app));
            s.slide = None;
        }
        let _ = self.tx.send(Cmd::Start {
            path,
            app,
            slide,
            place,
        });
    }

    pub fn next(&self) {
        let _ = self.tx.send(Cmd::Next);
    }

    pub fn prev(&self) {
        let _ = self.tx.send(Cmd::Prev);
    }

    /// Ends the app's show, closes the deck if DT Show opened it, and forgets it.
    pub fn stop(&self) {
        if let Ok(mut s) = self.state.lock() {
            *s = State::default();
        }
        let _ = self.tx.send(Cmd::Stop);
    }

    /// Stops and closes the deck before DT Show quits, waiting a few seconds at
    /// most, so no PowerPoint or Keynote document is left behind.
    pub fn shutdown(&self) {
        let (done, wait) = channel();
        if self.tx.send(Cmd::Shutdown(done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(4));
        }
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
    // The deck the app has open for DT Show (Stop always reaches it, even after
    // a failed start), and whether the show is worth polling.
    let mut deck: Option<Deck> = None;
    let mut polling = false;
    let mut started_at = Instant::now();
    loop {
        let wait = if polling {
            POLL_EVERY
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(wait) {
            Ok(Cmd::Start {
                path,
                app,
                slide,
                place,
            }) => {
                close_deck(&mut runner, &mut deck);
                polling = false;
                match start_deck(&mut runner, app, &path, slide, place) {
                    Ok(d) => {
                        deck = Some(d);
                        polling = true;
                        started_at = Instant::now();
                    }
                    Err((d, e)) => {
                        log::warn!("{} không bắt đầu được: {e}", app.name());
                        // Nothing is left open in the app after a failed start.
                        deck = d;
                        close_deck(&mut runner, &mut deck);
                        set(&|s| s.phase = Phase::Failed(e.clone()));
                    }
                }
            }
            Ok(cmd @ (Cmd::Next | Cmd::Prev)) => {
                if polling && let Some(d) = &deck {
                    let script = if matches!(cmd, Cmd::Next) {
                        Script::Next
                    } else {
                        Script::Prev
                    };
                    if let Err(e) = runner.run(d.app, script, &[]) {
                        log::warn!("{}: {e}", d.app.name());
                    }
                }
            }
            Ok(Cmd::Stop) => {
                polling = false;
                close_deck(&mut runner, &mut deck);
                continue;
            }
            Ok(Cmd::Shutdown(done)) => {
                close_deck(&mut runner, &mut deck);
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                close_deck(&mut runner, &mut deck);
                return;
            }
        }
        let Some(app) = deck.as_ref().map(|d| d.app).filter(|_| polling) else {
            continue;
        };
        let poll = match runner.run(app, Script::Poll, &[]) {
            Ok(out) => parse_poll(&out),
            Err(e) => {
                log::debug!("{}: {e}", app.name());
                None
            }
        };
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
                // Leave PowerPoint's black end screen for DT Show's next item, and
                // close the deck DT Show opened (Keynote makes a new document each
                // time it opens a PowerPoint file).
                close_deck(&mut runner, &mut deck);
                polling = false;
                set(&|s| s.phase = Phase::Ended);
            }
            (Phase::Starting, _) if started_at.elapsed() > START_TIMEOUT => {
                polling = false;
                close_deck(&mut runner, &mut deck);
                log::warn!(
                    "{} không bắt đầu trình chiếu sau {} giây",
                    app.name(),
                    START_TIMEOUT.as_secs()
                );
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
///
/// AppleScript compiles a whole script before running it, and a term the app does
/// not know is a compile error that `try` cannot catch. So the scripts a show
/// needs (Open, Run, Next, Prev, Stop, Poll) use only terms that have worked on the
/// owner's Mac; newer terms live in the optional Prepare, Place and Close.
fn source(app: App, script: Script) -> &'static str {
    match (app, script) {
        (App::Keynote, Script::Open) => {
            r#"on run argv
    set f to POSIX file (item 1 of argv)
    set launched to not (application "Keynote" is running)
    tell application "Keynote"
        set before to count of documents
        set d to open f
        set opened to (count of documents) > before
        set nm to name of d
    end tell
    return nm & linefeed & (opened as text) & linefeed & (launched as text)
end run"#
        }
        (App::Keynote, Script::Run) => {
            r#"on run argv
    set nm to item 1 of argv
    set n to (item 2 of argv) as integer
    tell application "Keynote"
        activate
        set d to front document
        try
            set d to document nm
        end try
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
        (App::Keynote, Script::Close) => {
            r#"on run argv
    if not (application "Keynote" is running) then return
    set nm to item 1 of argv
    tell application "Keynote"
        if (item 2 of argv) is "true" then
            try
                close document nm saving no
            end try
        end if
        if (item 3 of argv) is "true" and (count of documents) is 0 then quit
    end tell
end run"#
        }
        (App::Keynote, Script::Poll) => {
            r#"if application "Keynote" is running then
    tell application "Keynote"
        if playing then return "playing " & (slide number of current slide of front document)
    end tell
end if
return "stopped""#
        }
        // Keynote's scripting has neither a show type nor a screen.
        (App::Keynote, Script::Prepare | Script::Place) => "return",
        // DT Office is driven through its socket (`Apps`), never AppleScript.
        (App::DtOffice, _) => "return",
        (App::PowerPoint, Script::Open) => {
            r#"on run argv
    set p to item 1 of argv
    set launched to not (application "Microsoft PowerPoint" is running)
    tell application "Microsoft PowerPoint"
        set before to count of presentations
        open (POSIX file p)
        set pres to active presentation
        set opened to (count of presentations) > before
        set nm to name of pres
    end tell
    return nm & linefeed & (opened as text) & linefeed & (launched as text)
end run"#
        }
        (App::PowerPoint, Script::Prepare) => {
            // argv: name, "window" or "screen", x, y, width, height of the target
            // in points from the top left of the main screen. The full screen
            // show opens on the screen that holds the deck's window.
            r#"on run argv
    set mode to item 2 of argv
    set x to (item 3 of argv) as integer
    set y to (item 4 of argv) as integer
    tell application "Microsoft PowerPoint"
        set pres to active presentation
        try
            set left position of document window 1 to x + 40
            set top of document window 1 to y + 40
        end try
        set ss to slide show settings of pres
        if mode is "window" then
            set show type of ss to slide show type window
        else
            set show type of ss to slide show type speaker
        end if
    end tell
end run"#
        }
        (App::PowerPoint, Script::Run) => {
            r#"on run argv
    set n to (item 2 of argv) as integer
    tell application "Microsoft PowerPoint"
        activate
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
        (App::PowerPoint, Script::Place) => {
            r#"on run argv
    set x to (item 3 of argv) as integer
    set y to (item 4 of argv) as integer
    set w to (item 5 of argv) as integer
    set h to (item 6 of argv) as integer
    tell application "Microsoft PowerPoint"
        set sw to slide show window 1
        set left position of sw to x
        set top of sw to y
        set width of sw to w
        set height of sw to h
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
        (App::PowerPoint, Script::Close) => {
            r#"on run argv
    if not (application "Microsoft PowerPoint" is running) then return
    set nm to item 1 of argv
    tell application "Microsoft PowerPoint"
        if (item 2 of argv) is "true" then
            try
                close presentation nm saving no
            end try
        end if
        if (item 3 of argv) is "true" and (count of presentations) is 0 then quit
    end tell
end run"#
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
            Script::Open => {
                std::thread::sleep(Duration::from_millis(300));
                return Ok("Fake deck\ntrue\nfalse".into());
            }
            Script::Run => {
                std::thread::sleep(Duration::from_millis(300));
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

/// The real apps: DT Office through its socket, the others through AppleScript.
#[derive(Default)]
struct Apps {
    office: crate::dtoffice::ShowLink,
}

impl Runner for Apps {
    fn run(&mut self, app: App, script: Script, args: &[String]) -> Result<String, String> {
        if app != App::DtOffice {
            return Osascript.run(app, script, args);
        }
        use crate::dtoffice::Step;
        let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
        let num = |i: usize| arg(i).parse::<f32>().unwrap_or(0.0);
        let step = match script {
            Script::Open => Step::Open(arg(0)),
            Script::Run => Step::Run {
                slide: arg(1).parse().unwrap_or(1),
                rect: [num(3), num(4), num(5), num(6)],
                window: arg(2) == "window",
            },
            Script::Next => Step::Next,
            Script::Prev => Step::Prev,
            Script::Stop => Step::Stop,
            Script::Poll => Step::Poll,
            // DT Office places its show itself and keeps its editor tab
            Script::Prepare | Script::Place | Script::Close => return Ok(String::new()),
        };
        self.office.run(step)
    }
}

struct Osascript;

impl Runner for Osascript {
    fn run(&mut self, app: App, script: Script, args: &[String]) -> Result<String, String> {
        let timeout = if matches!(script, Script::Open | Script::Run) {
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
        for choice in DeckPlayer::ALL {
            assert_eq!(app_for(Path::new("a.docx"), choice), None);
            assert_eq!(app_for(Path::new("a.pdf"), choice), None);
            if !cfg!(target_os = "macos") {
                assert_eq!(app_for(Path::new("a.pptx"), choice), None);
            }
        }
    }

    #[test]
    fn placement_travels_as_whole_points() {
        let r = egui::Rect::from_min_size(egui::pos2(1440.0, -12.4), egui::vec2(1920.0, 1080.6));
        assert_eq!(
            Placement::Screen(r).args(),
            ["screen", "1440", "-12", "1920", "1081"].map(String::from)
        );
        assert_eq!(Placement::Window(r).args()[0], "window");
    }

    type Calls = Arc<Mutex<Vec<(Script, Vec<String>)>>>;

    /// Answers polls from a script and records every call.
    struct Fake {
        polls: Arc<Mutex<VecDeque<&'static str>>>,
        calls: Calls,
        /// Scripts that fail, like a term this app does not know.
        broken: Vec<Script>,
    }

    impl Runner for Fake {
        fn run(&mut self, _app: App, script: Script, args: &[String]) -> Result<String, String> {
            self.calls.lock().unwrap().push((script, args.to_vec()));
            if self.broken.contains(&script) {
                return Err("syntax error (-2741)".into());
            }
            if script == Script::Open {
                return Ok("Deck.pptx\ntrue\nfalse\n".into());
            }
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
                broken: vec![Script::Prepare, Script::Place],
            },
            || {},
        );
        let window = egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(1280.0, 720.0));
        show.start(
            "/tmp/deck.pptx".into(),
            App::PowerPoint,
            2,
            Placement::Window(window),
        );
        let s = wait_for(&show, |s| s.slide == Some(2));
        assert_eq!(
            s.phase,
            Phase::Playing,
            "đang chiếu sau khi app hiện slide, dù bước chọn màn hình lỗi"
        );
        show.next();
        let s = wait_for(&show, |s| s.phase == Phase::Ended);
        assert_eq!(s.phase, Phase::Ended, "hết bài thì báo kết thúc");
        assert_eq!(s.slide, Some(3));
        let calls = calls.lock().unwrap();
        let strings = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(calls[0], (Script::Open, strings(&["/tmp/deck.pptx"])));
        assert_eq!(
            calls[1],
            (
                Script::Prepare,
                strings(&["Deck.pptx", "window", "100", "80", "1280", "720"])
            )
        );
        assert_eq!(
            calls[2],
            (
                Script::Run,
                strings(&["Deck.pptx", "2", "window", "100", "80", "1280", "720"])
            )
        );
        assert_eq!(calls[3].0, Script::Place);
        assert!(calls.iter().any(|c| c.0 == Script::Next));
        let n = calls.len();
        assert_eq!(
            calls[n - 2].0,
            Script::Stop,
            "rời màn hình kết thúc đen của PowerPoint"
        );
        assert_eq!(
            calls[n - 1],
            (Script::Close, strings(&["Deck.pptx", "true", "false"])),
            "đóng tài liệu DT Show đã mở"
        );
    }

    /// DT Office can take many seconds to launch: steps pressed meanwhile reach it
    /// once it plays, and none is sent after a start that failed.
    #[test]
    fn steps_pressed_while_the_app_opens_reach_it_after_the_start() {
        struct Slow {
            calls: Calls,
            fail: bool,
        }
        impl Runner for Slow {
            fn run(
                &mut self,
                _app: App,
                script: Script,
                args: &[String],
            ) -> Result<String, String> {
                self.calls.lock().unwrap().push((script, args.to_vec()));
                match script {
                    Script::Open => Ok("deck.pptx\nfalse\nfalse".into()),
                    Script::Run => {
                        std::thread::sleep(Duration::from_millis(300));
                        if self.fail {
                            Err("DT Office không mở được kênh điều khiển".into())
                        } else {
                            Ok(String::new())
                        }
                    }
                    Script::Poll => Ok("playing 1".into()),
                    _ => Ok(String::new()),
                }
            }
        }
        for fail in [false, true] {
            let calls: Calls = Arc::new(Mutex::new(Vec::new()));
            let show = Slideshow::with_runner(
                Slow {
                    calls: calls.clone(),
                    fail,
                },
                || {},
            );
            let screen =
                egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1080.0));
            show.start(
                "/tmp/deck.pptx".into(),
                App::DtOffice,
                1,
                Placement::Screen(screen),
            );
            show.next();
            show.next();
            let s = wait_for(&show, |s| !matches!(s.phase, Phase::Starting));
            std::thread::sleep(Duration::from_millis(100));
            let sent = |what: Script| calls.lock().unwrap().iter().filter(|c| c.0 == what).count();
            if fail {
                assert!(matches!(s.phase, Phase::Failed(_)));
                assert_eq!(sent(Script::Next), 0, "không gửi bước nào sau khi mở lỗi");
            } else {
                assert_eq!(s.phase, Phase::Playing);
                assert_eq!(
                    sent(Script::Next),
                    2,
                    "hai lần Kế bấm lúc đang mở đều tới app"
                );
            }
        }
    }

    #[test]
    fn stopping_from_dt_show_is_not_an_end() {
        let polls = Arc::new(Mutex::new(VecDeque::from(["playing 1"])));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let show = Slideshow::with_runner(
            Fake {
                polls,
                calls: calls.clone(),
                broken: vec![],
            },
            || {},
        );
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1080.0));
        show.start(
            "/tmp/deck.key".into(),
            App::Keynote,
            1,
            Placement::Screen(screen),
        );
        wait_for(&show, |s| s.phase == Phase::Playing);
        show.stop();
        std::thread::sleep(Duration::from_millis(800));
        let s = show.state();
        assert_eq!(s.phase, Phase::Idle);
        let scripts: Vec<Script> = calls.lock().unwrap().iter().map(|c| c.0).collect();
        assert!(
            scripts.ends_with(&[Script::Stop, Script::Close]),
            "{scripts:?}"
        );
    }

    #[test]
    fn a_failed_run_closes_the_deck_at_once() {
        let polls = Arc::new(Mutex::new(VecDeque::from(["playing 1"])));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let show = Slideshow::with_runner(
            Fake {
                polls,
                calls: calls.clone(),
                broken: vec![Script::Run],
            },
            || {},
        );
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1080.0));
        show.start(
            "/tmp/a.pptx".into(),
            App::Keynote,
            1,
            Placement::Screen(screen),
        );
        let s = wait_for(&show, |s| matches!(s.phase, Phase::Failed(_)));
        assert!(matches!(s.phase, Phase::Failed(_)));
        show.shutdown();
        let scripts: Vec<Script> = calls.lock().unwrap().iter().map(|c| c.0).collect();
        assert_eq!(
            scripts,
            [Script::Open, Script::Run, Script::Stop, Script::Close],
            "Keynote không có bước chọn màn hình; lỗi thì đóng tài liệu ngay"
        );
    }
    /// Against a running DT Office (development build):
    /// `DT_SHOW_DTOFFICE_CONTROL=<control.json> DT_SHOW_DTO_DECK=<deck.pptx>
    /// cargo test real_dt_office_show -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_dt_office_show() {
        let deck = PathBuf::from(std::env::var_os("DT_SHOW_DTO_DECK").expect("DT_SHOW_DTO_DECK"));
        assert_eq!(app_for(&deck, DeckPlayer::Auto), Some(App::DtOffice));
        let show = Slideshow::with_runner(Apps::default(), || {});
        let window = egui::Rect::from_min_size(egui::pos2(700.0, 400.0), egui::vec2(800.0, 450.0));
        show.start(deck, App::DtOffice, 2, Placement::Window(window));
        let s = wait_for(&show, |s| s.slide == Some(2));
        assert_eq!(
            (s.phase, s.slide),
            (Phase::Playing, Some(2)),
            "chiếu từ slide 2"
        );
        show.next();
        let s = wait_for(&show, |s| s.slide == Some(3));
        assert_eq!(s.slide, Some(3), "Kế sang slide 3");
        show.prev();
        let s = wait_for(&show, |s| s.slide == Some(2));
        assert_eq!(s.slide, Some(2), "Trước về slide 2");
        eprintln!("đang chiếu slide {:?}", s.slide);
        std::thread::sleep(Duration::from_millis(1500));
        for _ in 0..4 {
            show.next();
        }
        let s = wait_for(&show, |s| s.phase == Phase::Ended);
        assert_eq!(s.phase, Phase::Ended, "qua slide cuối thì kết thúc");
        show.shutdown();
    }

    /// Every slide of a long deck, like the owner's 57-slide one, with two steps
    /// pressed while DT Office is still opening it: `DT_SHOW_DTOFFICE_CONTROL=…
    /// DT_SHOW_DTO_DECK=<deck> DT_SHOW_DTO_SLIDES=<count> cargo test
    /// real_dt_office_long_deck -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_dt_office_long_deck() {
        let deck = PathBuf::from(std::env::var_os("DT_SHOW_DTO_DECK").expect("DT_SHOW_DTO_DECK"));
        let total: usize = std::env::var("DT_SHOW_DTO_SLIDES")
            .expect("DT_SHOW_DTO_SLIDES")
            .parse()
            .unwrap();
        let show = Slideshow::with_runner(Apps::default(), || {});
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 720.0));
        show.start(deck, App::DtOffice, 1, Placement::Screen(screen));
        show.next();
        show.next();
        let s = wait_for(&show, |s| s.slide == Some(3));
        assert_eq!(
            (s.phase, s.slide),
            (Phase::Playing, Some(3)),
            "hai lần Kế bấm lúc đang mở đã tới DT Office"
        );
        for n in 4..=total {
            show.next();
            let s = wait_for(&show, |s| s.slide == Some(n));
            assert_eq!(s.slide, Some(n), "Kế sang slide {n}");
        }
        eprintln!("đã chiếu hết {total} slide");
        show.prev();
        let s = wait_for(&show, |s| s.slide == Some(total - 1));
        assert_eq!(s.slide, Some(total - 1), "Trước về slide {}", total - 1);
        show.next();
        show.next();
        let s = wait_for(&show, |s| s.phase == Phase::Ended);
        assert_eq!(s.phase, Phase::Ended, "qua slide cuối thì kết thúc");
        show.shutdown();
    }
}
