//! Operator window, audience window and stage display.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, CursorIcon, FontId, Key, Layout, Modifiers, RichText, Sense,
    TextureHandle, Ui, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};

use crate::capture::{self, WindowInfo, WindowRef};
use crate::dtoffice;
use crate::live::{Live, MAX_ZOOM, Stroke, Tool, format_duration, format_remaining};
use crate::media::{Media, MediaKey};
use crate::model::{
    AUDIO_EXTENSIONS, Corner, Cursor, DeckPlayer, DocKind, FILE_EXTENSION, Fit, Item, ItemKind,
    ItemMusic, PageView, Show, TransitionKind, UNSUPPORTED_MEDIA, document_kind, extension_of,
    file_dialog_filters, first_presentable, next_cursor, prev_cursor, rotated_size,
};
use crate::platform::{self, MenuAction, NativeMenu, SHORTCUT};
use crate::remote::{ItemInfo, ListEntry, RemoteCmd, RemoteServer, Snapshot};
use crate::render::{self, Audience, fit_canvas, paint_item, paint_program, preview_frame};
use crate::slideshow::{self, Phase, Placement, Slideshow};
use crate::theme;
use crate::update::{self, Status as UpdateStatus, Updater};

const PEN_COLORS: [[u8; 3]; 5] = [
    [230, 40, 40],
    [255, 214, 10],
    [40, 200, 90],
    [40, 130, 255],
    [255, 255, 255],
];
const STAGE_PRESETS: [&str; 4] = ["Còn 5 phút", "Còn 2 phút", "Kết thúc ngay", "Nói to hơn"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Next,
    Prev,
    ToggleBlack,
    StartStop,
    Stop,
    /// Pause or resume the live video / sound.
    MediaPlayPause,
    StopMusic,
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

/// Where the audience picture goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Output {
    /// A normal window: move it, resize it, share it in a video call.
    Window,
    /// Covers this screen (`platform::Display::id`), borderless.
    Screen(u32),
}

/// What starts once the operator has chosen where to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartFrom {
    /// The selected item, or the first one.
    Show,
    Item(usize),
}

/// A deck PowerPoint or Keynote is playing for the live item.
struct InApp {
    item: uuid::Uuid,
    app: slideshow::App,
    /// DT Show has taken the front back once the show was up on another screen.
    refocused: bool,
}

pub struct DtShowApp {
    show: Show,
    file: Option<PathBuf>,
    saved_show: Show,
    live: Live,
    media: Media,
    remote: RemoteServer,
    selected: Option<usize>,
    slideshow: Slideshow,
    updater: Updater,
    update_window: bool,
    in_app: Option<InApp>,
    /// The live item whose app show ended or failed: it stays a still PDF until
    /// it is taken again.
    in_app_off: Option<uuid::Uuid>,
    /// The deck already told that its app cannot play in a window.
    window_notice: Option<uuid::Uuid>,
    /// Why the app last failed to play a deck, kept in the inspector (a toast is
    /// gone too soon to read during a show).
    deck_error: Option<(uuid::Uuid, String)>,
    /// Last place of the audience window in "Cửa sổ ứng dụng" mode, where
    /// PowerPoint's windowed show goes.
    audience_rect: Option<egui::Rect>,
    /// Where the audience window goes; chosen each time a show starts.
    output: Output,
    /// The "Chiếu ra đâu?" chooser is open; starts this when a choice is made.
    choosing_output: Option<StartFrom>,
    /// The operator has picked an output before (it is then suggested again).
    output_chosen: bool,
    /// Connected screens, refreshed every few seconds and when the chooser opens.
    displays: Vec<crate::platform::Display>,
    displays_at: Option<Instant>,
    stage_window: bool,
    show_qr: bool,
    qr: Option<(String, TextureHandle)>,
    toast: Option<(String, Instant)>,
    confirm_discard: Option<PendingFileAction>,
    native_menu: NativeMenu,
    /// When the phone preview was last captured, and what was on screen then.
    preview_taken: Option<(Instant, u64)>,
    /// Where the live preview ("Đang chiếu") was painted this frame, in points of
    /// the main window: the phone preview is cut out of a screenshot of it.
    live_canvas: Option<egui::Rect>,
    /// Phones connected at the last frame: a new one closes the QR window, which
    /// would otherwise sit on top of the live preview the phone is shown.
    phones: usize,
    /// The "Chọn cửa sổ để chiếu" dialog, while it is open.
    window_picker: Option<WindowPicker>,
    /// The operator chose the dark look (kept between launches).
    dark_ui: bool,
}

/// Where the light / dark choice is kept (eframe's app storage).
const DARK_UI_KEY: &str = "dark_ui";

/// Picking open windows for a "Cửa sổ đang mở" item.
struct WindowPicker {
    /// Adds the windows to this item; `None` makes a new item.
    target: Option<uuid::Uuid>,
    open: Vec<WindowInfo>,
    listed: Instant,
    /// Window numbers ticked, in the order they were ticked.
    chosen: Vec<u32>,
}

impl WindowPicker {
    fn new(target: Option<uuid::Uuid>) -> Self {
        Self {
            target,
            open: capture::windows(),
            listed: Instant::now(),
            chosen: Vec::new(),
        }
    }
}

/// The item title for windows: the app and window of one, the apps of several.
fn windows_title(windows: &[WindowRef]) -> String {
    match windows {
        [] => "Cửa sổ đang mở".into(),
        [w] => truncate(&w.label(), 60),
        many => {
            let mut apps: Vec<&str> = Vec::new();
            for w in many {
                if !apps.contains(&w.app.as_str()) {
                    apps.push(&w.app);
                }
            }
            truncate(&format!("{} cửa sổ: {}", many.len(), apps.join(", ")), 60)
        }
    }
}

#[derive(Clone)]
enum PendingFileAction {
    New,
    Open,
    OpenPath(PathBuf),
    Quit,
}

impl DtShowApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let dark_ui = cc
            .storage
            .and_then(|s| eframe::get_value::<bool>(s, DARK_UI_KEY))
            .unwrap_or(false);
        theme::apply(ctx, dark_ui);
        install_fonts(ctx);
        let mut app = Self {
            show: Show::default(),
            file: None,
            saved_show: Show::default(),
            live: Live::default(),
            media: Media::new(ctx),
            remote: RemoteServer::new(ctx),
            selected: None,
            slideshow: Slideshow::new(ctx),
            updater: Updater::new(ctx),
            update_window: false,
            in_app: None,
            in_app_off: None,
            window_notice: None,
            deck_error: None,
            audience_rect: None,
            output: Output::Window,
            choosing_output: None,
            output_chosen: false,
            displays: Vec::new(),
            displays_at: None,
            stage_window: false,
            show_qr: false,
            qr: None,
            toast: None,
            confirm_discard: None,
            native_menu: NativeMenu::new(ctx),
            preview_taken: None,
            live_canvas: None,
            phones: 0,
            window_picker: None,
            dark_ui,
        };
        match open {
            Some(path) => app.open_path(path),
            None => {
                app.show = crate::demo::demo_show();
                app.saved_show = app.show.clone();
                app.selected = first_presentable(&app.show.items);
            }
        }
        // A document double-clicked in Finder may have launched the app.
        app.handle_os_open_requests(ctx);
        app
    }

    /// Files handed over by the OS (Finder double-click, drop on the Dock icon).
    fn handle_os_open_requests(&mut self, ctx: &egui::Context) {
        let files = platform::take_opened_files();
        if files.is_empty() {
            return;
        }
        let (shows, media): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(FILE_EXTENSION))
        });
        if let Some(show) = shows.into_iter().last() {
            self.request_file_action(PendingFileAction::OpenPath(show), ctx);
        }
        self.add_paths(&media);
    }

    fn toggle_remote(&mut self) {
        if self.remote.is_running() {
            self.remote.stop();
            self.show_qr = false;
        } else {
            self.remote.start();
            self.show_qr = self.remote.is_running();
            self.qr = None;
            if let Some(e) = self.remote.last_error.clone() {
                self.notify(e);
            }
        }
    }

    // ───────────────────────── files ─────────────────────────

    fn dirty(&self) -> bool {
        self.show != self.saved_show
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn open_path(&mut self, path: PathBuf) {
        match Show::load(&path) {
            Ok(show) => {
                self.stop_presenting();
                self.media.playback.stop_all();
                self.live = Live::default();
                self.saved_show = show.clone();
                self.show = show;
                self.selected = first_presentable(&self.show.items);
                self.prepare_documents();
                log::info!("opened show {}", path.display());
                self.notify(format!("Đã mở {}", path.display()));
                self.file = Some(path);
            }
            Err(e) => self.notify(format!("Không mở được tệp: {e}")),
        }
    }

    fn run_file_action(&mut self, action: PendingFileAction, ctx: &egui::Context) {
        match action {
            PendingFileAction::New => {
                self.stop_presenting();
                self.media.playback.stop_all();
                self.show = Show::default();
                self.saved_show = self.show.clone();
                self.file = None;
                self.live = Live::default();
                self.selected = None;
            }
            PendingFileAction::Open => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Chương trình DT Show", &[FILE_EXTENSION])
                    .pick_file()
                {
                    self.open_path(path);
                }
            }
            PendingFileAction::OpenPath(path) => self.open_path(path),
            PendingFileAction::Quit => {
                self.saved_show = self.show.clone();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn request_file_action(&mut self, action: PendingFileAction, ctx: &egui::Context) {
        if self.dirty() {
            self.confirm_discard = Some(action);
        } else {
            self.run_file_action(action, ctx);
        }
    }

    fn save(&mut self, save_as: bool) -> bool {
        let path = match (&self.file, save_as) {
            (Some(p), false) => p.clone(),
            _ => {
                let name = format!("{}.{FILE_EXTENSION}", sanitize_file_name(&self.show.title));
                match rfd::FileDialog::new()
                    .add_filter("Chương trình DT Show", &[FILE_EXTENSION])
                    .set_file_name(name)
                    .save_file()
                {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        match self.show.save(&path) {
            Ok(()) => {
                self.saved_show = self.show.clone();
                self.notify(format!("Đã lưu {}", path.display()));
                self.file = Some(path);
                true
            }
            Err(e) => {
                self.notify(format!("Lưu thất bại: {e}"));
                false
            }
        }
    }

    // ───────────────────────── show control ─────────────────────────

    /// Steps of each item (PDF pages or page parts), for playlist navigation.
    fn pages(&self) -> impl Fn(&Item) -> Option<usize> + '_ {
        |item| match &item.kind {
            ItemKind::Pdf {
                path,
                view,
                rotation,
                ..
            } => self
                .media
                .page_cuts(path, *view, *rotation)
                .map(|c| c.len()),
            _ => None,
        }
    }

    /// "Trang 2/10" or "Trang 2/10 · phần 1/3" for a step of a PDF item.
    fn step_label(&self, item: &Item, step: usize) -> Option<String> {
        let ItemKind::Pdf {
            path,
            view,
            rotation,
            ..
        } = &item.kind
        else {
            return None;
        };
        let cuts = self.media.page_cuts(path, *view, *rotation)?;
        let pages = self.media.page_count(path)?;
        let cut = cuts.get(step)?;
        let parts: Vec<_> = cuts.iter().filter(|c| c.page == cut.page).collect();
        if parts.len() > 1 {
            let k = parts.iter().position(|c| *c == cut).unwrap_or(0);
            Some(format!(
                "Trang {}/{pages} · phần {}/{}",
                cut.page + 1,
                k + 1,
                parts.len()
            ))
        } else if pages > 1 {
            Some(format!("Trang {}/{pages}", cut.page + 1))
        } else {
            None
        }
    }

    /// Starts converting documents (PowerPoint, Word…) right away, so they are ready
    /// by the time they go live.
    fn prepare_documents(&mut self) {
        for item in &self.show.items {
            if let ItemKind::Pdf { path, .. } = &item.kind
                && crate::convert::needs_conversion(path)
            {
                self.media.prefetch(&MediaKey::pdf_page(path, 0, false));
            }
        }
    }

    fn start_presenting(&mut self) {
        let start = self
            .selected
            .filter(|&i| self.show.items.get(i).is_some_and(Item::is_presentable))
            .or_else(|| first_presentable(&self.show.items));
        self.live.presenting = true;
        self.live.blackout = false;
        self.live.show_started = Some(Instant::now());
        self.live.go_to(
            &self.show.items,
            start.map(|index| Cursor { index, step: 0 }),
        );
    }

    fn stop_presenting(&mut self) {
        crate::platform::uncover();
        self.live.presenting = false;
        self.live.current = None;
        self.live.transition = None;
        self.live.show_started = None;
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Next if self.app_drives_steps() => self.app_step(true),
            Action::Prev if self.app_drives_steps() => self.app_step(false),
            Action::Next => self.step(true),
            Action::Prev => self.step(false),
            Action::ToggleBlack => {
                if self.live.presenting {
                    self.live.blackout = !self.live.blackout;
                    self.live.transition = Some(crate::live::ActiveTransition {
                        from: if self.live.blackout {
                            self.live.current
                        } else {
                            None
                        },
                        kind: TransitionKind::Fade,
                        started: Instant::now(),
                        duration: Duration::from_millis(400),
                        direction: 1.0,
                    });
                }
            }
            Action::StartStop => {
                if self.live.presenting {
                    self.stop_presenting()
                } else if self.choosing_output.is_some() {
                    self.choosing_output = None;
                } else {
                    self.ask_output(StartFrom::Show)
                }
            }
            Action::Stop => self.stop_presenting(),
            Action::MediaPlayPause => self.media.playback.toggle_pause_main(),
            Action::StopMusic => self.media.playback.stop_music(),
            Action::ZoomIn => self.live.zoom_at(1.25, pos2(0.5, 0.5)),
            Action::ZoomOut => self.live.zoom_at(0.8, pos2(0.5, 0.5)),
            Action::ZoomReset => self.live.reset_zoom(),
        }
    }

    /// The live item, if the show is on.
    fn live_item(&self) -> Option<&Item> {
        self.live
            .current
            .filter(|_| self.live.presenting)
            .and_then(|c| self.show.items.get(c.index))
    }

    /// Time left on the live item: countdown, timed image, or the video / sound.
    fn remaining(&self) -> Option<Duration> {
        self.live.remaining(&self.show.items).or_else(|| {
            let item = self.live_item()?;
            self.media.playback.remaining(item.id)
        })
    }

    fn should_auto_advance(&self) -> bool {
        if self.live.should_auto_advance(&self.show.items) {
            return true;
        }
        let Some(item) = self.live_item() else {
            return false;
        };
        let auto = match &item.kind {
            ItemKind::Video { auto_advance, .. } => *auto_advance,
            ItemKind::Audio {
                auto_advance,
                background: false,
                ..
            } => *auto_advance,
            _ => false,
        };
        auto && self.media.playback.finished(item.id)
    }

    fn step(&mut self, forward: bool) {
        if !self.live.presenting {
            self.start_presenting();
            return;
        }
        self.live.blackout = false;
        let Some(cur) = self.live.current else {
            let first = first_presentable(&self.show.items).map(|index| Cursor { index, step: 0 });
            self.live.go_to(&self.show.items, first);
            return;
        };
        let target = {
            let pages = self.pages();
            if forward {
                next_cursor(&self.show.items, cur, pages)
            } else {
                prev_cursor(&self.show.items, cur, pages)
            }
        };
        if let Some(t) = target {
            self.live.go_to(&self.show.items, Some(t));
            self.selected = Some(t.index);
        }
    }

    /// The live deck PowerPoint or Keynote should play: item id, file and app.
    fn deck_for_app(&self) -> Option<(uuid::Uuid, PathBuf, slideshow::App)> {
        if !self.live.presenting {
            return None;
        }
        let item = self.show.items.get(self.live.current?.index)?;
        let ItemKind::Pdf {
            path,
            play_in_app: true,
            player,
            ..
        } = &item.kind
        else {
            return None;
        };
        if self.in_app_off == Some(item.id) {
            return None;
        }
        Some((item.id, path.clone(), slideshow::app_for(path, *player)?))
    }

    /// Where the app's show goes: over the audience window, or full screen on the
    /// chosen display.
    fn deck_placement(&self) -> Placement {
        let fallback = || {
            let screen = self
                .displays
                .iter()
                .find(|d| Some(d.id) == platform::operator_display())
                .or(self.displays.first())
                .map(|d| d.rect)
                .filter(|r| r.area() > 0.0)
                .unwrap_or(egui::Rect::from_min_size(
                    pos2(0.0, 0.0),
                    vec2(1440.0, 900.0),
                ));
            let size = vec2(1280.0, 720.0).min(screen.size() * 0.8);
            egui::Rect::from_center_size(screen.center(), size)
        };
        match self.output {
            Output::Window => Placement::Window(self.audience_rect.unwrap_or_else(fallback)),
            Output::Screen(id) => Placement::Screen(
                self.display(id)
                    .map(|d| d.rect)
                    .filter(|r| r.area() > 0.0)
                    .unwrap_or_else(fallback),
            ),
        }
    }

    /// Next and Previous go to the app while it plays (or is opening) the deck.
    fn app_drives_steps(&self) -> bool {
        self.in_app.is_some()
            && matches!(
                self.slideshow.state().phase,
                Phase::Starting | Phase::Playing
            )
    }

    /// Next / Previous while the app plays the deck, or is still opening it.
    ///
    /// While it opens (DT Office may take a while to launch), the stills move at
    /// once, so the operator is never stuck on slide 1, and the same steps queue up
    /// for the app: it starts at the slide asked, then takes them, and its first
    /// poll lines the stills up with it again. If it never starts, the stills are
    /// already where the operator went.
    fn app_step(&mut self, forward: bool) {
        let send = |show: &Slideshow| {
            if forward { show.next() } else { show.prev() }
        };
        if self.slideshow.state().phase == Phase::Starting {
            let before = self.live.current.map(|c| c.index);
            self.step(forward);
            if self.live.current.map(|c| c.index) == before {
                send(&self.slideshow);
            }
            return;
        }
        if !forward && self.live.current.is_some_and(|c| c.step == 0) {
            // Slide 1: back to the previous playlist item.
            self.step(false);
        } else {
            send(&self.slideshow);
        }
    }

    /// Starts and stops the app's show as items go live, follows its slide, and
    /// moves on when it ends.
    fn sync_slideshow(&mut self) {
        let live_id = self
            .live
            .current
            .and_then(|c| self.show.items.get(c.index))
            .map(|i| i.id);
        if self.in_app_off.is_some() && self.in_app_off != live_id {
            self.in_app_off = None;
        }
        let want = match self.deck_for_app() {
            // Keynote only plays full screen, which would cover the operator's
            // screen in window mode: the deck shows as stills instead.
            Some((item, _, app)) if self.output == Output::Window && !app.plays_in_window() => {
                if self.window_notice != Some(item) {
                    self.window_notice = Some(item);
                    self.notify(format!(
                        "{} chỉ chiếu được toàn màn hình, nên với \"Cửa sổ ứng dụng\" DT Show \
                         chiếu ảnh tĩnh. Muốn có hiệu ứng: chọn Chiếu ra màn hình khác, \
                         hoặc chọn PowerPoint ở mục này.",
                        app.name()
                    ));
                }
                None
            }
            want => want,
        };
        if want.as_ref().map(|w| w.0) != self.in_app.as_ref().map(|d| d.item) {
            if self.in_app.take().is_some() {
                self.slideshow.stop();
                platform::activate_app();
            }
            if let Some((item, path, app)) = want {
                let slide = self.live.current.map_or(1, |c| c.step + 1);
                let place = self.deck_placement();
                log::info!(
                    "{} chiếu {} từ slide {slide}, {place:?}",
                    app.name(),
                    path.display()
                );
                self.slideshow.start(path, app, slide, place);
                self.in_app = Some(InApp {
                    item,
                    app,
                    refocused: false,
                });
            }
        }
        let Some(deck) = &mut self.in_app else { return };
        let (item, app) = (deck.item, deck.app);
        // PowerPoint's show on another screen stays up while DT Show is in front,
        // so the operator keeps the run sheet and the keys. On the operator's own
        // screen, or in window mode, the app keeps the front.
        if !deck.refocused && self.slideshow.state().phase == Phase::Playing {
            deck.refocused = true;
            if let Output::Screen(id) = self.output
                && app == slideshow::App::PowerPoint
                && platform::operator_display().is_some_and(|op| op != id)
            {
                platform::activate_app();
            }
        }
        let state = self.slideshow.state();
        let pages = self
            .live
            .current
            .and_then(|c| self.show.items.get(c.index))
            .and_then(|i| (self.pages())(i));
        match state.phase {
            Phase::Playing => {
                if let (Some(n), Some(cur)) = (state.slide, self.live.current.as_mut()) {
                    let step = n
                        .saturating_sub(1)
                        .min(pages.unwrap_or(n).saturating_sub(1));
                    cur.step = step;
                }
            }
            Phase::Ended => {
                log::info!(
                    "{} kết thúc trình chiếu ở slide {:?}",
                    app.name(),
                    state.slide
                );
                self.in_app = None;
                self.in_app_off = Some(item);
                platform::activate_app();
                let at_end = match (state.slide, pages) {
                    (Some(n), Some(p)) => n >= p,
                    _ => false,
                };
                if at_end {
                    if let Some(cur) = self.live.current.as_mut() {
                        cur.step = pages.unwrap_or(1).saturating_sub(1);
                    }
                    self.step(true);
                } else {
                    self.notify(format!(
                        "{} đã dừng trình chiếu: DT Show chiếu ảnh tĩnh của slide. Bấm Kế để tiếp tục.",
                        app.name()
                    ));
                }
            }
            Phase::Failed(e) => {
                log::warn!("{} không chiếu được: {e}", app.name());
                self.deck_error = Some((item, format!("{}: {e}", app.name())));
                self.in_app = None;
                self.in_app_off = Some(item);
                platform::activate_app();
                self.notify(format!(
                    "Không chiếu được bằng {}: {e} Đang chiếu ảnh tĩnh.",
                    app.name()
                ));
            }
            Phase::Starting | Phase::Idle => {}
        }
    }

    /// The app's own slide show is on the audience screen, so DT Show's audience
    /// window steps aside (it comes back on top for black-out).
    fn app_on_screen(&self) -> bool {
        self.in_app.is_some()
            && !self.live.blackout
            && self.slideshow.state().phase == Phase::Playing
    }

    /// From the operator UI: while showing, goes live at once; before the show,
    /// asks where to show first.
    fn take_or_ask(&mut self, index: usize) {
        if self.live.presenting {
            self.go_live(index);
        } else {
            self.ask_output(StartFrom::Item(index));
        }
    }

    fn ask_output(&mut self, from: StartFrom) {
        self.refresh_displays(true);
        self.choosing_output = Some(from);
    }

    fn refresh_displays(&mut self, now: bool) {
        let stale = self
            .displays_at
            .is_none_or(|at| at.elapsed() > Duration::from_secs(3));
        if now || stale {
            self.displays = crate::platform::displays();
            self.displays_at = Some(Instant::now());
        }
    }

    fn display(&self, id: u32) -> Option<&crate::platform::Display> {
        self.displays.iter().find(|d| d.id == id)
    }

    /// Screens other than the operator's: TVs, projectors, LED walls.
    fn extended_displays(&self) -> Vec<crate::platform::Display> {
        let here = crate::platform::operator_display();
        self.displays
            .iter()
            .filter(|d| Some(d.id) != here)
            .cloned()
            .collect()
    }

    fn output_label(&self, output: Output) -> String {
        match output {
            Output::Window => "Cửa sổ ứng dụng".into(),
            Output::Screen(id) if Some(id) == crate::platform::operator_display() => {
                "Toàn màn hình (màn hình này)".into()
            }
            Output::Screen(id) => match self.display(id) {
                Some(d) => format!("Màn hình mở rộng: {}", d.name),
                None => "Màn hình đã ngắt".into(),
            },
        }
    }

    /// The choice Enter takes: the last one if it still exists, else a second
    /// screen, else full screen here.
    fn suggested_output(&self) -> Output {
        let valid = |o: Output| match o {
            Output::Window => true,
            Output::Screen(id) => self.display(id).is_some(),
        };
        if self.output_chosen && valid(self.output) {
            return self.output;
        }
        if let Some(d) = self.extended_displays().first() {
            return Output::Screen(d.id);
        }
        match crate::platform::operator_display() {
            Some(id) => Output::Screen(id),
            None => Output::Window,
        }
    }

    fn start_on(&mut self, output: Output, from: StartFrom) {
        self.output = output;
        self.output_chosen = true;
        self.choosing_output = None;
        match from {
            StartFrom::Show => self.start_presenting(),
            StartFrom::Item(i) => self.go_live(i),
        }
    }

    /// "Chiếu ra đâu?": like the Mac's own screen mirroring menu, asked each time a
    /// show starts so nothing has to be set up in advance.
    fn output_chooser(&mut self, ctx: &egui::Context) {
        let Some(from) = self.choosing_output else {
            return;
        };
        let extended = self.extended_displays();
        let here = crate::platform::operator_display();
        let suggested = self.suggested_output();
        let mut picked: Option<Output> = None;

        let mut options: Vec<(Output, String, String, bool)> = Vec::new();
        if extended.is_empty() {
            options.push((
                Output::Window,
                "🖥  Màn hình mở rộng".into(),
                "Chưa thấy màn hình ngoài. Cắm TV hoặc máy chiếu, rồi chọn \"Mở rộng\" \
                 (không phải \"Phản chiếu\") trong Cài đặt hệ thống › Màn hình."
                    .into(),
                false,
            ));
        }
        for d in &extended {
            options.push((
                Output::Screen(d.id),
                format!("🖥  Màn hình mở rộng: {}", d.name),
                "Khán giả chỉ thấy nội dung trên màn hình này; máy Mac giữ bảng điều khiển, \
                 ghi chú và mục kế tiếp. Nên dùng cho sự kiện."
                    .into(),
                true,
            ));
        }
        if let Some(id) = here {
            options.push((
                Output::Screen(id),
                "💻  Toàn màn hình".into(),
                "Phủ kín màn hình này. Dùng khi máy đang phản chiếu sang TV hoặc chỉ có một \
                 màn hình. Điều khiển bằng phím mũi tên, bút trình chiếu hoặc điện thoại; \
                 Esc để thoát."
                    .into(),
                true,
            ));
        }
        options.push((
            Output::Window,
            "🪟  Cửa sổ ứng dụng".into(),
            "Một cửa sổ kéo và đổi cỡ được: để tập dượt, hoặc để Zoom, Meet, OBS chia sẻ \
             riêng cửa sổ này."
                .into(),
            true,
        ));

        let modal = egui::Modal::new(egui::Id::unique("output_chooser")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.heading("Chiếu ra đâu?");
            ui.label(
                RichText::new("Enter chọn mục được đánh dấu · Esc huỷ").color(theme::p().text_weak),
            );
            ui.add_space(8.0);
            let mut n = 0;
            for (output, title, desc, enabled) in &options {
                let selected = *enabled && *output == suggested;
                let number = if *enabled {
                    n += 1;
                    format!("{n}. ")
                } else {
                    String::new()
                };
                let frame = egui::Frame::group(ui.style())
                    .fill(if selected {
                        theme::p().accent_soft
                    } else {
                        ui.visuals().faint_bg_color
                    })
                    .inner_margin(10.0);
                let resp = ui
                    .add_enabled_ui(*enabled, |ui| {
                        frame
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(format!("{number}{title}"))
                                        .strong()
                                        .size(15.0),
                                );
                                ui.label(
                                    RichText::new(desc).size(12.5).color(theme::p().text_weak),
                                );
                            })
                            .response
                    })
                    .inner
                    .interact(Sense::click());
                if *enabled && resp.clicked() {
                    picked = Some(*output);
                }
                if *enabled {
                    resp.on_hover_cursor(CursorIcon::PointingHand);
                }
                ui.add_space(4.0);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Huỷ").clicked() {
                    self.choosing_output = None;
                }
            });
        });

        let enabled: Vec<Output> = options.iter().filter(|o| o.3).map(|o| o.0).collect();
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, Key::Enter) {
                picked = Some(suggested);
            }
            for (k, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
                .into_iter()
                .enumerate()
            {
                if i.consume_key(egui::Modifiers::NONE, key)
                    && let Some(&o) = enabled.get(k)
                {
                    picked = Some(o);
                }
            }
        });
        if let Some(output) = picked {
            self.start_on(output, from);
        } else if modal.should_close() {
            self.choosing_output = None;
        }
    }

    fn go_live(&mut self, index: usize) {
        if !self.show.items.get(index).is_some_and(Item::is_presentable) {
            return;
        }
        if !self.live.presenting {
            self.live.presenting = true;
            self.live.show_started = Some(Instant::now());
        }
        self.live.blackout = false;
        self.live
            .go_to(&self.show.items, Some(Cursor { index, step: 0 }));
    }

    fn next_after_current(&self) -> Option<Cursor> {
        match self.live.current {
            Some(c) => next_cursor(&self.show.items, c, self.pages()),
            None => self
                .selected
                .filter(|&i| self.show.items.get(i).is_some_and(Item::is_presentable))
                .or_else(|| first_presentable(&self.show.items))
                .map(|index| Cursor { index, step: 0 }),
        }
    }

    // ───────────────────────── playlist editing ─────────────────────────

    /// Keeps the live and selected items pointing at the same items after the list changes.
    fn with_stable_indices(&mut self, f: impl FnOnce(&mut Vec<Item>)) {
        let cur_id = self
            .live
            .current
            .and_then(|c| self.show.items.get(c.index))
            .map(|i| i.id);
        let sel_id = self
            .selected
            .and_then(|i| self.show.items.get(i))
            .map(|i| i.id);
        f(&mut self.show.items);
        let find = |id| self.show.items.iter().position(|i| i.id == id);
        if let Some(c) = &mut self.live.current {
            match cur_id.and_then(find) {
                Some(idx) => c.index = idx,
                None => self.live.current = None,
            }
        }
        if let Some(t) = &mut self.live.transition {
            t.from = None;
        }
        self.selected = sel_id.and_then(find);
    }

    fn insert_items(&mut self, new_items: Vec<Item>) {
        if new_items.is_empty() {
            return;
        }
        let at = self
            .selected
            .map(|i| i + 1)
            .unwrap_or(self.show.items.len())
            .min(self.show.items.len());
        let n = new_items.len();
        self.with_stable_indices(|items| {
            items.splice(at..at, new_items);
        });
        self.selected = Some(at + n - 1);
        self.prepare_documents();
    }

    fn move_item(&mut self, from: usize, mut to: usize) {
        if from >= self.show.items.len() {
            return;
        }
        if to > from {
            to -= 1;
        }
        self.with_stable_indices(|items| {
            let it = items.remove(from);
            items.insert(to.min(items.len()), it);
        });
    }

    fn delete_item(&mut self, index: usize) {
        if index >= self.show.items.len() {
            return;
        }
        let was_selected = self.selected;
        self.with_stable_indices(|items| {
            items.remove(index);
        });
        if was_selected == Some(index) && !self.show.items.is_empty() {
            self.selected = Some(index.min(self.show.items.len() - 1));
        }
    }

    fn add_files_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        for (label, exts) in file_dialog_filters() {
            dialog = dialog.add_filter(label, &exts);
        }
        if let Some(paths) = dialog.pick_files() {
            self.add_paths(&paths);
        }
    }

    /// Adds files after the selected item, explaining the ones it cannot show.
    fn add_paths(&mut self, paths: &[PathBuf]) {
        let mut skipped = Vec::new();
        let items: Vec<Item> = paths
            .iter()
            .filter_map(|p| {
                let it = Item::from_path(p);
                if it.is_none() {
                    skipped.push(p);
                }
                it
            })
            .collect();
        self.insert_items(items);
        if skipped.is_empty() {
            return;
        }
        let video = skipped
            .iter()
            .any(|p| UNSUPPORTED_MEDIA.contains(&extension_of(p).as_str()));
        let names: Vec<String> = skipped
            .iter()
            .take(3)
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        let more = if skipped.len() > 3 { " …" } else { "" };
        let advice = if video {
            "Máy Mac không phát được định dạng này: hãy chuyển sang MP4 (video) hoặc MP3/M4A (nhạc), ví dụ bằng HandBrake."
        } else {
            "Định dạng chưa hỗ trợ."
        };
        self.notify(format!("Bỏ qua {}{more}. {advice}", names.join(", ")));
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        // Dropping a .dtshow file opens it as the show.
        if let Some(show_file) = dropped.iter().find(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(FILE_EXTENSION))
        }) {
            if !self.dirty() {
                self.open_path(show_file.clone());
            } else {
                self.notify("Hãy lưu chương trình hiện tại trước khi mở tệp khác.");
            }
            return;
        }
        self.add_paths(&dropped);
    }

    // ───────────────────────── frame loop ─────────────────────────

    fn global_shortcuts(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        let (save, save_as, open, new) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::S),
                i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S),
                i.consume_key(Modifiers::COMMAND, Key::O),
                i.consume_key(Modifiers::COMMAND, Key::N),
            )
        });
        if save_as {
            self.save(true);
        } else if save {
            self.save(false);
        }
        if open {
            self.request_file_action(PendingFileAction::Open, ctx);
        }
        if new {
            self.request_file_action(PendingFileAction::New, ctx);
        }
        if !ctx.text_edit_focused() {
            actions.extend(presenter_keys(ctx));
        }
        actions
    }

    fn snapshot(&self) -> Snapshot {
        let items = &self.show.items;
        let info = |c: Cursor| {
            let item = items.get(c.index)?;
            Some(ItemInfo {
                title: item.title.clone(),
                kind: item.kind.label().into(),
                notes: item.notes.clone(),
                step: self.step_label(item, c.step),
            })
        };
        let remaining = self.remaining();
        let media = self.media.playback.main_info();
        let music = self.media.playback.music_info().map(|m| {
            let title = self.music_title(m.item);
            if m.paused {
                format!("{title} (tạm dừng)")
            } else {
                title
            }
        });
        Snapshot {
            zoom: (self.live.zoom * 100.0).round() as u32,
            media_paused: media.map(|m| m.paused || m.finished),
            music,
            title: self.show.title.clone(),
            presenting: self.live.presenting,
            blackout: self.live.blackout,
            index: self.live.current.map(|c| c.index),
            current: self.live.current.and_then(info),
            next: self.next_after_current().and_then(info),
            remaining: remaining.map(format_remaining),
            remaining_secs: remaining.map(|d| d.as_secs()),
            item_elapsed: format_duration(self.live.item_elapsed()),
            show_elapsed: self.live.show_started.map(|t| format_duration(t.elapsed())),
            stage_message: self.live.stage_message.clone(),
            items: items
                .iter()
                .map(|i| ListEntry {
                    title: i.title.clone(),
                    kind: i.kind.label().into(),
                    section: !i.is_presentable(),
                })
                .collect(),
        }
    }

    fn needs_animation(&self) -> bool {
        let now = Instant::now();
        let transitioning = self.live.transition.is_some_and(|t| t.progress(now) < 1.0);
        let animated_item = self
            .live
            .current
            .and_then(|c| self.show.items.get(c.index))
            .is_some_and(|i| matches!(i.kind, ItemKind::ImageFolder { .. }));
        // Video and audio ask for their own repaints in `Playback::sync`.
        transitioning
            || animated_item
            || (self.live.presenting && self.show.overlays.ticker.enabled)
    }
}

/// Presenter keys (clickers send PageUp/PageDown or arrow keys).
/// The keys are consumed so Space never also activates a focused button.
fn presenter_keys(ctx: &egui::Context) -> Vec<Action> {
    fn any(i: &mut egui::InputState, keys: &[Key]) -> bool {
        keys.iter()
            .fold(false, |hit, k| i.consume_key(Modifiers::NONE, *k) | hit)
    }
    ctx.input_mut(|i| {
        let mut v = Vec::new();
        if any(
            i,
            &[Key::ArrowRight, Key::Space, Key::PageDown, Key::ArrowDown],
        ) {
            v.push(Action::Next);
        }
        if any(i, &[Key::ArrowLeft, Key::PageUp, Key::ArrowUp]) {
            v.push(Action::Prev);
        }
        if any(i, &[Key::B, Key::Period]) {
            v.push(Action::ToggleBlack);
        }
        if any(i, &[Key::F5]) {
            v.push(Action::StartStop);
        }
        if any(i, &[Key::K]) {
            v.push(Action::MediaPlayPause);
        }
        if any(i, &[Key::Plus, Key::Equals]) {
            v.push(Action::ZoomIn);
        }
        if any(i, &[Key::Minus]) {
            v.push(Action::ZoomOut);
        }
        if any(i, &[Key::Num0]) {
            v.push(Action::ZoomReset);
        }
        v
    })
}

impl eframe::App for DtShowApp {
    /// PowerPoint or Keynote must not keep playing, or keep documents DT Show
    /// opened, once DT Show is gone.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.slideshow.shutdown();
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, DARK_UI_KEY, &self.dark_ui);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.media.pump(&ctx);
        self.media.playback.sync(&ctx, &self.show, &self.live);
        self.handle_dropped_files(&ctx);

        let mut actions = self.global_shortcuts(&ctx);
        for m in self.native_menu.poll() {
            match m {
                MenuAction::New => self.request_file_action(PendingFileAction::New, &ctx),
                MenuAction::Open => self.request_file_action(PendingFileAction::Open, &ctx),
                MenuAction::Save => {
                    self.save(false);
                }
                MenuAction::SaveAs => {
                    self.save(true);
                }
                MenuAction::StartStop => actions.push(Action::StartStop),
                MenuAction::Black => actions.push(Action::ToggleBlack),
                MenuAction::Next => actions.push(Action::Next),
                MenuAction::Prev => actions.push(Action::Prev),
                MenuAction::Remote => self.toggle_remote(),
                MenuAction::Stage => self.stage_window = !self.stage_window,
                MenuAction::CheckUpdates => self.check_updates(),
            }
        }
        self.handle_os_open_requests(&ctx);
        if platform::take_quit_request() {
            self.request_file_action(PendingFileAction::Quit, &ctx);
        }
        for cmd in self.remote.poll_commands() {
            match cmd {
                RemoteCmd::Next => actions.push(Action::Next),
                RemoteCmd::Prev => actions.push(Action::Prev),
                RemoteCmd::Black => actions.push(Action::ToggleBlack),
                RemoteCmd::Goto(i) => self.go_live(i),
                RemoteCmd::PlayPause => actions.push(Action::MediaPlayPause),
                RemoteCmd::StopMusic => actions.push(Action::StopMusic),
                RemoteCmd::Zoom { factor, x, y } => self.live.zoom_at(factor, pos2(x, y)),
                RemoteCmd::Pan { dx, dy } => self.live.pan(vec2(dx, dy)),
                RemoteCmd::ZoomReset => self.live.reset_zoom(),
            }
        }
        if self.live.presenting && !self.live.blackout && self.should_auto_advance() {
            actions.push(Action::Next);
        }

        // Closing the main window with unsaved changes asks first.
        if ctx.input(|i| i.viewport().close_requested()) && self.dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm_discard = Some(PendingFileAction::Quit);
        }

        self.top_bar(ui, &ctx, &mut actions);
        self.bottom_bar(ui, &mut actions);
        self.playlist_panel(ui, &ctx);
        self.inspector_panel(ui);
        self.live_canvas = None;
        egui::CentralPanel::default()
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                theme::card().show(ui, |ui| {
                    // the toolbar wraps inside this width instead of widening the card
                    let size = ui.available_size();
                    ui.set_min_size(size);
                    ui.set_max_width(size.x);
                    self.center(ui)
                });
            });

        self.sync_slideshow();
        if self.live.presenting && !self.app_on_screen() {
            actions.extend(self.audience_window(&ctx));
        }
        if self.live.presenting && self.remote.wants_preview() {
            self.capture_preview(&ctx);
        }
        if self.stage_window {
            self.stage_viewport(&ctx);
        }
        self.qr_window(&ctx);
        self.update_ui(&ctx);
        self.output_chooser(&ctx);
        self.window_picker_ui(&ctx);
        self.discard_dialog(&ctx);
        self.toast_ui(&ctx);

        for a in actions {
            self.apply(a);
        }

        platform::set_unsaved_changes(self.dirty());
        self.native_menu.sync(
            self.live.presenting,
            self.remote.is_running(),
            self.stage_window,
        );

        if self.remote.is_running() {
            let snap = self.snapshot();
            self.remote.publish(snap);
        }

        let title = format!(
            "{}{} — DT Show",
            if self.dirty() { "● " } else { "" },
            self.file
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.show.title.clone())
        );
        ctx.send_viewport_cmd(ViewportCommand::Title(title));

        if self.needs_animation() {
            ctx.request_repaint();
        } else if self.live.presenting || self.stage_window || self.remote.is_running() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}

// ───────────────────────── UI regions ─────────────────────────

impl DtShowApp {
    fn top_bar(&mut self, ui: &mut Ui, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::Panel::top("top")
            .frame(theme::bar_frame())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    brand(ui);
                    ui.add_space(4.0);
                    ui.menu_button("Tệp", |ui| {
                        if ui.button(format!("Mới  ({SHORTCUT}N)")).clicked() {
                            self.request_file_action(PendingFileAction::New, ctx);
                            ui.close();
                        }
                        if ui.button(format!("Mở…  ({SHORTCUT}O)")).clicked() {
                            self.request_file_action(PendingFileAction::Open, ctx);
                            ui.close();
                        }
                        if ui.button(format!("Lưu  ({SHORTCUT}S)")).clicked() {
                            self.save(false);
                            ui.close();
                        }
                        if ui.button("Lưu thành…").clicked() {
                            self.save(true);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Kiểm tra cập nhật…").clicked() {
                            self.check_updates();
                            ui.close();
                        }
                        if ui
                            .button("Mở nhật ký…")
                            .on_hover_text("Tệp ghi lại lỗi trên máy này; gửi kèm khi cần hỗ trợ")
                            .clicked()
                        {
                            platform::reveal_log();
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut self.dark_ui, "Giao diện tối")
                            .on_hover_text("Nền tối cho phòng tối; tắt để dùng giao diện sáng")
                            .changed()
                        {
                            theme::apply(ctx, self.dark_ui);
                        }
                        if ui.button("Chương trình mẫu").clicked() {
                            self.show = crate::demo::demo_show();
                            self.file = None;
                            self.selected = first_presentable(&self.show.items);
                            ui.close();
                        }
                    });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.show.title)
                            .desired_width(220.0)
                            .hint_text("Tên chương trình"),
                    );
                    ui.separator();

                    let (label, color) = if self.live.presenting {
                        ("■ Dừng chiếu", Color32::from_rgb(98, 108, 132))
                    } else {
                        ("▶ Bắt đầu chiếu", theme::p().live)
                    };
                    if ui
                        .add(theme::filled(label, color).min_size(vec2(0.0, 30.0)))
                        .on_hover_text("F5")
                        .clicked()
                    {
                        actions.push(Action::StartStop);
                    }
                    let black = ui
                        .add_enabled(
                            self.live.presenting,
                            egui::Button::selectable(self.live.blackout, "Màn đen"),
                        )
                        .on_hover_text("Phím B");
                    if black.clicked() {
                        actions.push(Action::ToggleBlack);
                    }
                    let music_title = self
                        .media
                        .playback
                        .music_info()
                        .map(|m| self.music_title(m.item));
                    let label = match &music_title {
                        Some(t) => {
                            RichText::new(format!("♪ {}", truncate(t, 22))).color(theme::p().music)
                        }
                        None => RichText::new("♪ Nhạc"),
                    };
                    ui.menu_button(label, |ui| self.music_menu(ui))
                        .response
                        .on_hover_text("Nhạc nền, nhạc kèm mục, loa phát");

                    ui.separator();
                    ui.label("Chiếu ra:");
                    self.refresh_displays(false);
                    let mut output = self.output;
                    let here = crate::platform::operator_display();
                    let mut choices: Vec<Output> = self
                        .extended_displays()
                        .iter()
                        .map(|d| Output::Screen(d.id))
                        .collect();
                    choices.extend(here.map(Output::Screen));
                    choices.push(Output::Window);
                    let current = if self.output_chosen {
                        self.output_label(self.output)
                    } else {
                        "Hỏi khi bắt đầu chiếu".into()
                    };
                    // Leave room for the buttons on the right; a long choice is cut
                    // with "…" instead of running under them.
                    let right = if self.remote.is_running() {
                        300.0
                    } else {
                        230.0
                    };
                    let width = (ui.available_width() - right).clamp(90.0, 190.0);
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        egui::ComboBox::from_id_salt("output")
                            .selected_text(current)
                            .width(width)
                            .truncate()
                            .show_ui(ui, |ui| {
                                for o in choices {
                                    ui.selectable_value(&mut output, o, self.output_label(o));
                                }
                            })
                            .response
                            .on_hover_text("Đổi được cả khi đang chiếu");
                    });
                    if output != self.output {
                        self.output = output;
                        self.output_chosen = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let remote_on = self.remote.is_running();
                        if ui
                            .add(egui::Button::selectable(
                                remote_on,
                                if remote_on {
                                    "📱 Từ xa: BẬT"
                                } else {
                                    "📱 Từ xa"
                                },
                            ))
                            .on_hover_text("Điều khiển bằng điện thoại cùng mạng Wi-Fi")
                            .clicked()
                        {
                            self.toggle_remote();
                        }
                        if remote_on && ui.button("Mã QR").clicked() {
                            self.show_qr = true;
                        }
                        ui.toggle_value(&mut self.stage_window, "🎤 Màn sân khấu");
                    });
                });
            });
    }

    fn bottom_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        egui::Panel::bottom("bottom").frame(theme::bar_frame()).show(ui, |ui| {
            ui.horizontal(|ui| {
                let big = |t: &str| egui::Button::new(RichText::new(t).size(20.0).strong()).min_size(vec2(150.0, 46.0)).corner_radius(12);
                if ui.add(big("◀  Trước")).on_hover_text("← / PageUp").clicked() {
                    actions.push(Action::Prev);
                }
                let accent = theme::p().accent;
                if ui
                    .add(
                        egui::Button::new(RichText::new("Kế  ▶").size(20.0).strong().color(Color32::WHITE))
                            .fill(accent)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(12)
                            .min_size(vec2(170.0, 46.0)),
                    )
                    .on_hover_text("→ / Space / PageDown / bút trình chiếu")
                    .clicked()
                {
                    actions.push(Action::Next);
                }
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    let now = chrono::Local::now().format("%H:%M:%S").to_string();
                    ui.label(RichText::new(now).monospace().size(18.0));
                    if let Some(t) = self.live.show_started {
                        ui.label(RichText::new(format!("Đã chiếu {}", format_duration(t.elapsed()))).weak());
                    }
                });
                if let Some(rem) = self.remaining() {
                    ui.add_space(16.0);
                    let secs = rem.as_secs();
                    let color = if secs <= 10 {
                        theme::p().danger
                    } else if secs <= 30 {
                        theme::p().warn
                    } else {
                        theme::p().text
                    };
                    ui.label(RichText::new(format!("Còn {}", format_remaining(rem))).monospace().size(22.0).color(color));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("Kéo ảnh, PDF, PowerPoint, Word, video, nhạc vào cửa sổ  ·  → Kế  ·  ← Trước  ·  B Màn đen  ·  K Dừng/phát  ·  + − 0 Phóng to  ·  F5 Chiếu")
                            .weak()
                            .small(),
                    );
                });
            });
            ui.add_space(4.0);
        });
    }

    fn playlist_panel(&mut self, ui: &mut Ui, _ctx: &egui::Context) {
        egui::Panel::left("playlist").resizable(true).default_size(320.0).size_range(240.0..=480.0).frame(theme::panel_frame()).show(ui, |ui| {
          theme::card().show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Danh sách chiếu").size(18.0).strong());
                let count = self.show.items.iter().filter(|i| i.is_presentable()).count();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::chip(ui, &format!("{count} mục"));
                });
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("＋ Tệp…").on_hover_text("Ảnh, PDF, PowerPoint, Keynote, Word, Excel, video, nhạc").clicked() {
                    self.add_files_dialog();
                }
                if ui
                    .button("＋ Cửa sổ…")
                    .on_hover_text("Chiếu một hay nhiều cửa sổ đang mở: trình duyệt, bảng tính, Zoom…")
                    .clicked()
                {
                    self.window_picker = Some(WindowPicker::new(None));
                }
                if ui.button("＋ Thư mục ảnh…").clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder()
                        && let Some(it) = Item::from_path(&dir) {
                            self.insert_items(vec![it]);
                        }
                ui.menu_button("＋ Khác", |ui| {
                    let mut add = None;
                    if ui.button("Chữ").clicked() {
                        add = Some(Item::new("Chữ", ItemKind::default_text()));
                    }
                    if ui.button("Đếm ngược").clicked() {
                        add = Some(Item::new("Đếm ngược 5 phút", ItemKind::default_countdown()));
                    }
                    if ui.button("Đồng hồ").clicked() {
                        add = Some(Item::new("Đồng hồ", ItemKind::Clock { background: [8, 8, 12] }));
                    }
                    if ui.button("Bảng trắng").clicked() {
                        add = Some(Item::new("Bảng trắng", ItemKind::Whiteboard { background: [250, 250, 248] }));
                    }
                    if ui.button("Màn đen").clicked() {
                        add = Some(Item::new("Màn đen", ItemKind::Blank { color: [0, 0, 0] }));
                    }
                    ui.separator();
                    if ui.button("Phần (tiêu đề nhóm)").clicked() {
                        add = Some(Item::new("Phần mới", ItemKind::Section { color: [232, 74, 39] }));
                    }
                    if let Some(it) = add {
                        self.insert_items(vec![it]);
                        ui.close();
                    }
                });
            });
            ui.separator();

            let mut move_op: Option<(usize, usize)> = None;
            let mut go_live: Option<usize> = None;
            let live_index = self.live.current.map(|c| c.index);
            let next_index = self.next_after_current().map(|c| c.index);
            let music_item = self.media.playback.music_info().map(|m| m.item);
            let mut number = 0;

            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if self.show.items.is_empty() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Danh sách trống").size(16.0));
                        ui.label(RichText::new("Kéo ảnh, PDF, PowerPoint, Keynote, Word, Excel,\nvideo, nhạc hoặc thư mục ảnh vào đây,\nhoặc dùng các nút ＋ ở trên.").weak());
                    });
                }
                for idx in 0..self.show.items.len() {
                    let item = &self.show.items[idx];
                    let is_section = !item.is_presentable();
                    if !is_section {
                        number += 1;
                    }
                    let row = ui.horizontal(|ui| {
                        let handle_id = ui.scope_id().with(("drag", item.id));
                        ui.dnd_drag_source(handle_id, idx, |ui| {
                            ui.label(RichText::new("⠿").color(theme::p().text_weak).size(16.0))
                                .on_hover_cursor(CursorIcon::Grab)
                        });
                        let c = theme::p();
                        let resp = if is_section {
                            section_row(ui, &item.title, theme::kind_color(&item.kind))
                        } else {
                            let badge = if live_index == Some(idx) {
                                Some(("● ĐANG CHIẾU", c.live))
                            } else if next_index == Some(idx) && self.live.presenting {
                                Some(("KẾ TIẾP", c.next))
                            } else if music_item == Some(item.id) {
                                Some(("♪ ĐANG PHÁT", c.music))
                            } else {
                                None
                            };
                            item_row(
                                ui,
                                ItemRow {
                                    color: theme::kind_color(&item.kind),
                                    icon: item.kind.icon(),
                                    number,
                                    title: &item.title,
                                    kind: item.kind.label(),
                                    selected: self.selected == Some(idx),
                                    live: live_index == Some(idx),
                                    badge,
                                },
                            )
                        };
                        if resp.clicked() {
                            self.selected = Some(idx);
                        }
                        if resp.double_clicked() {
                            go_live = Some(idx);
                        }
                        resp.on_hover_text(if is_section { "Phần" } else { "Bấm đúp để chiếu ngay" });
                    });
                    let response = row.response;
                    if let (Some(pointer), Some(_)) =
                        (ui.input(|i| i.pointer.interact_pos()), response.dnd_hover_payload::<usize>())
                    {
                        let r = response.rect;
                        let above = pointer.y < r.center().y;
                        let y = if above { r.top() - 2.0 } else { r.bottom() + 2.0 };
                        ui.painter().hline(r.x_range(), y, egui::Stroke::new(2.5, theme::p().accent));
                        if let Some(dragged) = response.dnd_release_payload::<usize>() {
                            let to = if above { idx } else { idx + 1 };
                            move_op = Some((*dragged, to));
                        }
                    }
                }
            });
            if let Some((from, to)) = move_op {
                self.move_item(from, to);
            }
            if let Some(i) = go_live {
                self.take_or_ask(i);
            }
          });
        });
    }

    fn inspector_panel(&mut self, ui: &mut Ui) {
        // The id changed when rows that widened the panel to its maximum were
        // fixed, so the width saved by older versions is not restored. On a small
        // window the panel may take at most a third of it.
        let max = (ui.ctx().content_rect().width() * 0.34).clamp(260.0, 480.0);
        egui::Panel::right("item_panel")
            .resizable(true)
            .default_size(300.0)
            .size_range(260.0..=max)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let full = |ui: &mut Ui| ui.set_width(ui.available_width());
                        theme::card().show(ui, |ui| {
                            full(ui);
                            self.item_inspector(ui);
                        });
                        ui.add_space(8.0);
                        theme::card().show(ui, |ui| {
                            full(ui);
                            self.stage_controls(ui);
                        });
                        ui.add_space(8.0);
                        theme::card().show(ui, |ui| {
                            full(ui);
                            self.overlay_controls(ui);
                        });
                    });
            });
    }

    fn item_inspector(&mut self, ui: &mut Ui) {
        let Some(idx) = self.selected.filter(|&i| i < self.show.items.len()) else {
            ui.heading("Mục");
            ui.label(RichText::new("Chọn một mục trong danh sách để chỉnh.").weak());
            return;
        };
        let mut delete = false;
        let mut duplicate = false;
        let mut reload: Option<PathBuf> = None;
        let mut edit_in_office: Option<PathBuf> = None;
        let mut pick_windows: Option<uuid::Uuid> = None;
        let mut go = false;
        let mut start_music: Option<(uuid::Uuid, PathBuf)> = None;
        let mut stop_music = false;
        {
            let item = &mut self.show.items[idx];
            ui.horizontal(|ui| {
                ui.heading(item.kind.label());
            });
            ui.add(
                egui::TextEdit::singleline(&mut item.title)
                    .hint_text("Tên mục")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);

            match &mut item.kind {
                ItemKind::Section { color } => {
                    ui.horizontal(|ui| {
                        ui.label("Màu:");
                        ui.color_edit_button_srgb(color);
                    });
                }
                ItemKind::Image {
                    path,
                    fit,
                    auto_advance_secs,
                } => {
                    path_row(ui, path, &mut reload);
                    fit_row(ui, fit);
                    let mut auto = auto_advance_secs.is_some();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut auto, "Tự sang mục kế sau").changed() {
                            *auto_advance_secs = auto.then_some(10.0);
                        }
                        if let Some(s) = auto_advance_secs {
                            ui.add(
                                egui::DragValue::new(s)
                                    .range(1.0..=3600.0)
                                    .suffix(" giây")
                                    .speed(0.5),
                            );
                        }
                    });
                }
                ItemKind::ImageFolder {
                    path,
                    interval_secs,
                    fit,
                } => {
                    path_row(ui, path, &mut reload);
                    fit_row(ui, fit);
                    ui.horizontal(|ui| {
                        ui.label("Mỗi ảnh:");
                        ui.add(
                            egui::DragValue::new(interval_secs)
                                .range(1.0..=600.0)
                                .suffix(" giây")
                                .speed(0.2),
                        );
                    });
                    let n = self.media.folder_images(path).len();
                    ui.label(RichText::new(format!("{n} ảnh")).weak());
                }
                ItemKind::Pdf {
                    path,
                    view,
                    rotation,
                    play_in_app,
                    player,
                } => {
                    path_row(ui, path, &mut reload);
                    let office_reads = dtoffice::steps(&extension_of(path)).is_some();
                    if office_reads
                        && dtoffice::app().is_some()
                        && ui
                            .button("✎ Sửa trong DT Office")
                            .on_hover_text("Sửa và lưu trong DT Office, rồi bấm ⟳ để nạp bản mới")
                            .clicked()
                    {
                        edit_in_office = Some(path.clone());
                    }
                    if document_kind(&extension_of(path)) == Some(DocKind::Slides) {
                        let app = slideshow::app_for(path, *player);
                        let any_app = DeckPlayer::ALL
                            .iter()
                            .any(|&p| slideshow::app_for(path, p).is_some());
                        ui.add_enabled(
                            any_app,
                            egui::Checkbox::new(
                                play_in_app,
                                "Chiếu bằng DT Office/PowerPoint/Keynote (giữ hiệu ứng, video)",
                            ),
                        );
                        if any_app && *play_in_app {
                            ui.horizontal(|ui| {
                                ui.label("Chiếu bằng:");
                                let shown = match (*player, app) {
                                    (DeckPlayer::Auto, Some(a)) => {
                                        format!("Tự chọn ({})", a.name())
                                    }
                                    (p, _) => p.label().to_string(),
                                };
                                egui::ComboBox::from_id_salt("deck_player")
                                    .selected_text(shown)
                                    .show_ui(ui, |ui| {
                                        for p in DeckPlayer::ALL {
                                            ui.selectable_value(player, p, p.label());
                                        }
                                    });
                            });
                        }
                        let window_mode = self.output == Output::Window;
                        let (hint, warn) = match app {
                            Some(app) if *play_in_app && window_mode && !app.plays_in_window() => (
                                format!(
                                    "{} chỉ chiếu toàn màn hình. Khi Chiếu ra \"Cửa sổ ứng dụng\", \
                                     DT Show chiếu ảnh tĩnh; chọn màn hình khác hoặc PowerPoint \
                                     để có hiệu ứng.",
                                    app.name()
                                ),
                                true,
                            ),
                            Some(app) if *play_in_app => (
                                format!(
                                    "{} chiếu slide {}. Kế/Trước, bút trình chiếu và điện thoại \
                                     vẫn điều khiển; hết slide cuối tự sang mục sau. Logo, chữ \
                                     chạy của DT Show không hiện trên các slide này.",
                                    app.name(),
                                    if window_mode {
                                        "trong cửa sổ, đúng chỗ cửa sổ khán giả"
                                    } else {
                                        "toàn màn hình trên màn khán giả"
                                    }
                                ),
                                false,
                            ),
                            None if *play_in_app && any_app => {
                                (format!("Máy chưa cài {}.", player.label()), true)
                            }
                            Some(_) | None if any_app => (
                                "DT Show chiếu ảnh tĩnh của từng slide, có logo và chữ chạy, \
                                 không có hiệu ứng hay video."
                                    .into(),
                                false,
                            ),
                            _ => (
                                "Cài DT Office, PowerPoint hoặc Keynote (miễn phí) để chiếu có \
                                 hiệu ứng và video; hiện chiếu ảnh tĩnh."
                                    .into(),
                                false,
                            ),
                        };
                        ui.label(RichText::new(hint).size(12.0).color(if warn {
                            theme::p().warn
                        } else {
                            theme::p().text_weak
                        }));
                        if let Some((_, e)) =
                            self.deck_error.as_ref().filter(|(id, _)| *id == item.id)
                        {
                            ui.label(
                                RichText::new(format!("Lần chiếu trước lỗi: {e}"))
                                    .size(12.0)
                                    .color(theme::p().danger),
                            );
                        }
                    }
                    let error = self
                        .media
                        .error(&MediaKey::pdf_page(path, 0, false))
                        .map(str::to_owned);
                    let status = if self.media.converting(path) {
                        RichText::new(if office_reads && dtoffice::cli().is_some() {
                            "Đang chuyển sang PDF bằng DT Office… (lần sau mở ngay)"
                        } else if cfg!(target_os = "macos") {
                            "Đang chuyển sang PDF… (lần sau mở ngay). Nếu PowerPoint, Word hay \
                             Excel hỏi quyền truy cập thư mục, bấm Cho phép (Grant Access)."
                        } else {
                            "Đang chuyển sang PDF… (lần sau mở ngay)"
                        })
                        .weak()
                    } else if let Some(e) = error {
                        RichText::new(e).color(theme::p().danger)
                    } else {
                        match self.media.page_count(path) {
                            Some(n) => {
                                RichText::new(format!("{n} trang · phím Kế lật trang")).weak()
                            }
                            None => RichText::new("Đang đọc số trang…").weak(),
                        }
                    };
                    ui.label(status);
                    ui.horizontal(|ui| {
                        ui.label("Hiện trang:");
                        egui::ComboBox::from_id_salt("page_view")
                            .selected_text(view.label())
                            .show_ui(ui, |ui| {
                                for v in PageView::ALL {
                                    ui.selectable_value(view, v, v.label());
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Xoay trang:");
                        if ui.button("⟲ 90°").on_hover_text("Xoay trái").clicked() {
                            *rotation = (*rotation + 270) % 360;
                        }
                        if ui.button("⟳ 90°").on_hover_text("Xoay phải").clicked() {
                            *rotation = (*rotation + 90) % 360;
                        }
                        ui.label(RichText::new(format!("{rotation}°")).weak());
                    });
                    let portrait = self
                        .media
                        .page_sizes(path)
                        .and_then(|s| s.first().copied())
                        .is_some_and(|size| {
                            let [w, h] = rotated_size(size, *rotation);
                            h > w * 1.05
                        });
                    if portrait && *view == PageView::Page {
                        ui.label(
                            RichText::new(
                                "Trang dọc (A4): chọn \"Vừa chiều ngang\" để chữ to nhất trên máy chiếu, \
                                 phím Kế cuộn xuống từng đoạn. Trang có nội dung nằm ngang thì xoay 90°.",
                            )
                            .small()
                            .color(theme::p().warn),
                        );
                    }
                }
                ItemKind::Text {
                    text,
                    size,
                    color,
                    background,
                } => {
                    ui.add(
                        egui::TextEdit::multiline(text)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Cỡ chữ:");
                        ui.add(egui::DragValue::new(size).range(16.0..=300.0));
                        ui.label("Chữ:");
                        ui.color_edit_button_srgb(color);
                        ui.label("Nền:");
                        ui.color_edit_button_srgb(background);
                    });
                }
                ItemKind::Countdown {
                    label,
                    seconds,
                    auto_advance,
                    background,
                } => {
                    ui.add(
                        egui::TextEdit::singleline(label)
                            .hint_text("Dòng chữ phía trên")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        let mut m = *seconds / 60;
                        let mut s = *seconds % 60;
                        ui.label("Thời gian:");
                        let a = ui.add(egui::DragValue::new(&mut m).range(0..=599).suffix(" phút"));
                        let b = ui.add(egui::DragValue::new(&mut s).range(0..=59).suffix(" giây"));
                        if a.changed() || b.changed() {
                            *seconds = m * 60 + s;
                        }
                    });
                    ui.checkbox(auto_advance, "Hết giờ tự sang mục kế");
                    ui.horizontal(|ui| {
                        ui.label("Nền:");
                        ui.color_edit_button_srgb(background);
                    });
                }
                ItemKind::Clock { background } | ItemKind::Whiteboard { background } => {
                    ui.horizontal(|ui| {
                        ui.label("Nền:");
                        ui.color_edit_button_srgb(background);
                    });
                }
                ItemKind::Blank { color } => {
                    ui.horizontal(|ui| {
                        ui.label("Màu:");
                        ui.color_edit_button_srgb(color);
                    });
                }
                ItemKind::Windows {
                    windows,
                    fit,
                    background,
                } => {
                    let mut remove = None;
                    for (i, w) in windows.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .small_button("✕")
                                    .on_hover_text("Bỏ cửa sổ này khỏi mục")
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(format!("{}. {}", i + 1, w.label()))
                                            .truncate(),
                                    )
                                    .on_hover_text(w.label());
                                });
                            });
                        });
                    }
                    if let Some(i) = remove {
                        windows.remove(i);
                    }
                    if ui
                        .button("＋ Chọn cửa sổ…")
                        .on_hover_text("Thêm cửa sổ đang mở vào mục này")
                        .clicked()
                    {
                        pick_windows = Some(item.id);
                    }
                    fit_row(ui, fit);
                    ui.horizontal(|ui| {
                        ui.label("Nền:");
                        ui.color_edit_button_srgb(background);
                    });
                    ui.label(
                        RichText::new(
                            "Khán giả thấy cửa sổ kể cả khi nó bị che; cửa sổ thu nhỏ thì không \
                             chụp được. Nhiều cửa sổ được xếp cạnh nhau.",
                        )
                        .weak()
                        .small(),
                    );
                }
                ItemKind::Video {
                    path,
                    fit,
                    volume,
                    looping,
                    auto_advance,
                } => {
                    path_row(ui, path, &mut reload);
                    media_info_row(ui, &mut self.media, path);
                    fit_row(ui, fit);
                    volume_row(ui, volume);
                    ui.checkbox(looping, "Lặp lại");
                    ui.add_enabled(
                        !*looping,
                        egui::Checkbox::new(auto_advance, "Hết video tự sang mục kế"),
                    );
                }
                ItemKind::Audio {
                    path,
                    volume,
                    looping,
                    auto_advance,
                    background,
                    screen,
                } => {
                    path_row(ui, path, &mut reload);
                    media_info_row(ui, &mut self.media, path);
                    volume_row(ui, volume);
                    ui.checkbox(background, "Nhạc nền").on_hover_text(
                        "Phát tiếp khi chuyển sang các mục sau, tự nhỏ lại khi có video",
                    );
                    ui.checkbox(looping, "Lặp lại");
                    if !*background {
                        ui.add_enabled(
                            !*looping,
                            egui::Checkbox::new(auto_advance, "Hết nhạc tự sang mục kế"),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label("Màn khán giả khi chiếu mục này:");
                        ui.color_edit_button_srgb(screen);
                    });
                    if *background {
                        let playing = self
                            .media
                            .playback
                            .music_info()
                            .is_some_and(|m| m.item == item.id);
                        if playing {
                            if ui.button("■ Tắt nhạc nền").clicked() {
                                stop_music = true;
                            }
                        } else if ui
                            .button("♪ Phát nền ngay")
                            .on_hover_text("Phát mà không đổi màn khán giả, ví dụ nhạc đón khách trước giờ chiếu")
                            .clicked()
                        {
                            start_music = Some((item.id, path.clone()));
                        }
                    }
                }
            }

            if item.is_presentable() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Chuyển cảnh:");
                    egui::ComboBox::from_id_salt("transition")
                        .selected_text(item.transition.kind.label())
                        .show_ui(ui, |ui| {
                            for k in TransitionKind::ALL {
                                ui.selectable_value(&mut item.transition.kind, k, k.label());
                            }
                        });
                    if item.transition.kind != TransitionKind::Cut {
                        ui.add(
                            egui::DragValue::new(&mut item.transition.duration_secs)
                                .range(0.1..=3.0)
                                .speed(0.02)
                                .suffix(" s"),
                        );
                    }
                });
                if !matches!(item.kind, ItemKind::Audio { .. } | ItemKind::Video { .. }) {
                    ui.add_space(4.0);
                    music_attach_ui(ui, &mut item.music);
                }
                ui.add_space(4.0);
                ui.label("Ghi chú (chỉ bạn và màn sân khấu thấy):");
                ui.add(
                    egui::TextEdit::multiline(&mut item.notes)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("Ý chính, lời dẫn, tên người lên phát biểu…"),
                );
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if item.is_presentable() && ui.button("▶ Chiếu mục này").clicked() {
                    go = true;
                }
                if ui.button("Nhân bản").clicked() {
                    duplicate = true;
                }
                if ui
                    .button(RichText::new("Xoá").color(theme::p().danger))
                    .clicked()
                {
                    delete = true;
                }
            });
        }
        if let Some(p) = reload {
            self.media.invalidate(&p);
        }
        if let Some(id) = pick_windows {
            self.window_picker = Some(WindowPicker::new(Some(id)));
        }
        if let Some(p) = edit_in_office
            && let Err(e) = dtoffice::open_for_editing(&p)
        {
            self.notify(e);
        }
        if let Some((id, path)) = start_music
            && let Err(e) = self.media.playback.start_music(id, &path)
        {
            self.notify(format!("Không phát được nhạc: {e}"));
        }
        if stop_music {
            self.media.playback.stop_music();
        }
        if go {
            self.take_or_ask(idx);
        }
        if duplicate {
            let mut copy = self.show.items[idx].clone();
            copy.id = uuid::Uuid::new_v4();
            copy.title = format!("{} (bản sao)", copy.title);
            self.insert_items(vec![copy]);
        }
        if delete {
            self.delete_item(idx);
        }
    }

    fn stage_controls(&mut self, ui: &mut Ui) {
        ui.heading("Nhắn lên màn sân khấu");
        ui.horizontal_wrapped(|ui| {
            for p in STAGE_PRESETS {
                if ui.small_button(p).clicked() {
                    self.live.stage_message = p.to_string();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.live.stage_message)
                    .hint_text("Lời nhắn cho diễn giả")
                    .desired_width((ui.available_width() - 70.0).max(80.0)),
            );
            if ui.button("Xoá").clicked() {
                self.live.stage_message.clear();
            }
        });
        ui.label(
            RichText::new("Khán giả không bao giờ thấy lời nhắn này.")
                .weak()
                .small(),
        );
    }

    fn overlay_controls(&mut self, ui: &mut Ui) {
        ui.heading("Lớp phủ");
        let ov = &mut self.show.overlays;
        ui.checkbox(&mut ov.logo.enabled, "Logo ở góc");
        if ov.logo.enabled {
            ui.indent("logo", |ui| {
                ui.horizontal(|ui| {
                    let name = ov
                        .logo
                        .path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "(chưa chọn)".into());
                    ui.label(name);
                    if ui.button("Chọn…").clicked()
                        && let Some(p) = rfd::FileDialog::new()
                            .add_filter("Ảnh", &["png", "jpg", "jpeg", "webp"])
                            .pick_file()
                    {
                        ov.logo.path = Some(p);
                    }
                });
                egui::ComboBox::from_id_salt("corner")
                    .selected_text(ov.logo.corner.label())
                    .show_ui(ui, |ui| {
                        for c in Corner::ALL {
                            ui.selectable_value(&mut ov.logo.corner, c, c.label());
                        }
                    });
            });
        }
        ui.checkbox(&mut ov.lower_third.enabled, "Bảng tên diễn giả");
        if ov.lower_third.enabled {
            ui.indent("lt", |ui| {
                ui.add(egui::TextEdit::singleline(&mut ov.lower_third.name).hint_text("Họ tên"));
                ui.add(egui::TextEdit::singleline(&mut ov.lower_third.role).hint_text("Chức danh"));
            });
        }
        ui.checkbox(&mut ov.ticker.enabled, "Dòng thông báo chạy chữ");
        if ov.ticker.enabled {
            ui.indent("tk", |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut ov.ticker.text)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
            });
        }
    }

    fn center(&mut self, ui: &mut Ui) {
        // Drawing toolbar (wraps on narrow windows).
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().slider_width = 110.0;
            theme::pill(
                ui,
                "ĐANG CHIẾU",
                if self.live.presenting {
                    theme::p().live
                } else {
                    theme::p().text_weak
                },
            );
            ui.separator();
            for (tool, label, tip) in [
                (Tool::None, "🖱", "Không vẽ"),
                (Tool::Pen, "✏ Bút", "Vẽ lên nội dung đang chiếu"),
                (Tool::Highlighter, "▮ Dạ quang", "Tô sáng"),
                (Tool::Laser, "🔴 Laser", "Rê chuột trên khung để chỉ"),
            ] {
                if ui
                    .add(egui::Button::selectable(self.live.tool == tool, label))
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.live.tool = tool;
                    self.live.laser = None;
                }
            }
            for c in PEN_COLORS {
                let col = Color32::from_rgb(c[0], c[1], c[2]);
                let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                ui.painter().circle_filled(rect.center(), 7.0, col);
                ui.painter().circle_stroke(
                    rect.center(),
                    7.0,
                    egui::Stroke::new(1.0, theme::p().border),
                );
                if self.live.pen_color == c {
                    ui.painter().circle_stroke(
                        rect.center(),
                        9.0,
                        egui::Stroke::new(2.0, theme::p().text),
                    );
                }
                if resp.clicked() {
                    self.live.pen_color = c;
                }
            }
            if ui.button("Xoá nét").clicked() {
                self.live.clear_drawings(&self.show.items);
            }
            ui.separator();
            ui.spacing_mut().slider_width = 56.0;
            let center = pos2(0.5, 0.5);
            ui.label("Phóng to");
            if ui.small_button("－").on_hover_text("Phím -").clicked() {
                self.live.zoom_at(0.8, center);
            }
            let mut zoom = self.live.zoom;
            if ui
                .add(egui::Slider::new(&mut zoom, 1.0..=MAX_ZOOM).show_value(false))
                .on_hover_text(
                    "Chụm hai ngón trên trackpad (hoặc ⌘ + cuộn) trên khung để phóng to chỗ đó; \
                     kéo hoặc cuộn hai ngón để di chuyển; bấm đúp để về 100%",
                )
                .changed()
            {
                self.live.zoom_at(zoom / self.live.zoom, center);
            }
            if ui.small_button("＋").on_hover_text("Phím +").clicked() {
                self.live.zoom_at(1.25, center);
            }
            ui.label(format!("{:.0}%", self.live.zoom * 100.0));
            if self.live.zoom > 1.0 && ui.small_button("100%").on_hover_text("Phím 0").clicked() {
                self.live.reset_zoom();
            }
        });

        ui.add_space(4.0);
        // Ignore toolbar overflow: lay out inside the panel's real area only.
        let avail = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        // Side by side; on a narrow centre (small window, wide side panels) the
        // next item goes under the live preview instead of squeezing it.
        let narrow = avail.width() < 560.0;
        let (live_outer, side) = if narrow {
            let h = (avail.height() * 0.55).min(avail.width() * 9.0 / 16.0 + 70.0);
            let live = egui::Rect::from_min_max(avail.min, pos2(avail.max.x, avail.min.y + h));
            let side = egui::Rect::from_min_max(pos2(avail.min.x, live.max.y + 8.0), avail.max);
            (live, side)
        } else {
            let next_w = (avail.width() * 0.32).clamp(180.0, 420.0);
            let live =
                egui::Rect::from_min_max(avail.min, pos2(avail.max.x - next_w - 12.0, avail.max.y));
            let side = egui::Rect::from_min_max(pos2(live.max.x + 12.0, avail.min.y), avail.max);
            (live, side)
        };
        let live_canvas = fit_canvas(egui::Rect::from_min_size(
            live_outer.min,
            vec2(
                live_outer.width(),
                live_outer.height().min(live_outer.width() * 9.0 / 16.0),
            ),
        ));
        let live_canvas =
            egui::Rect::from_min_size(pos2(live_outer.min.x, live_outer.min.y), live_canvas.size());

        let resp = ui.allocate_rect(live_canvas, Sense::click_and_drag());
        self.live_canvas = Some(live_canvas);
        paint_program(
            ui.painter(),
            live_canvas,
            &self.show,
            &self.live,
            &mut self.media,
            Audience::Operator,
        );
        preview_frame(
            ui.painter(),
            live_canvas,
            if self.live.presenting {
                theme::p().live
            } else {
                theme::p().border
            },
        );
        if !self.live.presenting {
            render::note(
                ui.painter(),
                live_canvas,
                "Chưa chiếu — bấm ▶ Bắt đầu chiếu (F5)",
                18.0,
                Color32::from_gray(150),
            );
        } else if self.live.blackout {
            ui.painter().text(
                live_canvas.center_top() + vec2(0.0, 18.0),
                Align2::CENTER_CENTER,
                "MÀN ĐEN",
                FontId::proportional(16.0),
                Color32::from_gray(170),
            );
        }
        if let Some(deck) = &self.in_app {
            let state = self.slideshow.state();
            let pages = self
                .live
                .current
                .and_then(|c| self.show.items.get(c.index))
                .and_then(|i| (self.pages())(i));
            let msg = match (&state.phase, state.slide) {
                (Phase::Playing, Some(n)) => match pages {
                    Some(p) => format!("▶ {} đang chiếu · slide {n}/{p}", deck.app.name()),
                    None => format!("▶ {} đang chiếu · slide {n}", deck.app.name()),
                },
                _ => format!("Đang mở {}…", deck.app.name()),
            };
            let galley =
                ui.painter()
                    .layout_no_wrap(msg, FontId::proportional(14.0), Color32::WHITE);
            let at = live_canvas.left_top() + vec2(8.0, 8.0);
            ui.painter().rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand(5.0),
                4.0,
                Color32::from_black_alpha(190),
            );
            ui.painter().galley(at, galley, Color32::WHITE);
        }
        self.draw_interaction(ui, &resp, live_canvas);

        // Video / sound transport under the live preview.
        let bar = egui::Rect::from_min_max(
            pos2(live_canvas.min.x, live_canvas.max.y + 8.0),
            pos2(live_canvas.max.x, live_outer.max.y),
        );
        if bar.height() > 24.0 {
            let mut bar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar)
                    .layout(Layout::top_down(Align::Min)),
            );
            self.media_bar(&mut bar_ui);
        }

        // Next item + notes: right column, or under the live preview when narrow.
        let mut side_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(side)
                .layout(Layout::top_down(Align::Min)),
        );
        side_ui.horizontal(|ui| theme::pill(ui, "KẾ TIẾP", theme::p().next));
        let next_w = if narrow {
            side.width()
                .min((side.height() - 70.0) * 16.0 / 9.0)
                .max(120.0)
        } else {
            side.width()
        };
        let next_rect =
            egui::Rect::from_min_size(side_ui.cursor().min, vec2(next_w, next_w * 9.0 / 16.0));
        side_ui.allocate_rect(next_rect, Sense::hover());
        side_ui
            .painter()
            .rect_filled(next_rect, 0.0, Color32::BLACK);
        let next = self.next_after_current();
        match next.and_then(|c| self.show.items.get(c.index).map(|i| (c, i))) {
            Some((c, item)) => {
                paint_item(
                    side_ui.painter(),
                    next_rect,
                    item,
                    c.step,
                    Duration::ZERO,
                    1.0,
                    &mut self.media,
                    Audience::Operator,
                );
                let title = match self.step_label(item, c.step) {
                    Some(step) => format!("{} · {}", item.title, step.to_lowercase()),
                    None => item.title.clone(),
                };
                side_ui.label(RichText::new(title).strong());
            }
            None => {
                render::note(
                    side_ui.painter(),
                    next_rect,
                    "Hết danh sách",
                    14.0,
                    Color32::from_gray(140),
                );
            }
        }
        preview_frame(side_ui.painter(), next_rect, theme::p().next);

        side_ui.add_space(10.0);
        if let Some(item) = self.live.current.and_then(|c| self.show.items.get(c.index)) {
            side_ui.label(RichText::new("Ghi chú mục đang chiếu").weak());
            egui::ScrollArea::vertical()
                .id_salt("notes")
                .max_height(side_ui.available_height() - 10.0)
                .show(&mut side_ui, |ui| {
                    if item.notes.is_empty() {
                        ui.label(RichText::new("(không có ghi chú)").weak());
                    } else {
                        ui.label(RichText::new(&item.notes).size(16.0));
                    }
                });
        }
    }

    fn media_bar(&mut self, ui: &mut Ui) {
        let title_of = |id: uuid::Uuid| {
            self.show
                .items
                .iter()
                .find(|i| i.id == id)
                .map(|i| i.title.clone())
                .unwrap_or_default()
        };
        let clock = |secs: f64| format_duration(Duration::from_secs_f64(secs.max(0.0)));
        if let Some(m) = self.media.playback.main_info() {
            let title = title_of(m.item);
            ui.horizontal(|ui| {
                let stopped = m.paused || m.finished;
                if ui
                    .button(if stopped {
                        "▶ Phát"
                    } else {
                        "■ Tạm dừng"
                    })
                    .on_hover_text("Phím K")
                    .clicked()
                {
                    self.media.playback.toggle_pause_main();
                }
                let total = m.duration.unwrap_or(0.0);
                let time = format!("{} / {}", clock(m.position), clock(total));
                ui.spacing_mut().slider_width = (ui.available_width() - 130.0).max(60.0);
                let mut pos = m.position.min(total) as f32;
                let seek = ui.add_enabled(
                    total > 0.0,
                    egui::Slider::new(&mut pos, 0.0..=total.max(0.001) as f32).show_value(false),
                );
                if seek.changed() {
                    self.media.playback.seek_main(pos as f64);
                }
                ui.label(RichText::new(time).monospace());
            });
            let status = match &m.status {
                crate::playback::Status::Loading => {
                    Some(("Đang mở…".to_string(), theme::p().text_weak))
                }
                crate::playback::Status::Failed(e) => {
                    Some((format!("Lỗi: {e}"), theme::p().danger))
                }
                crate::playback::Status::Ready if m.finished => {
                    Some(("Đã phát hết".to_string(), theme::p().text_weak))
                }
                crate::playback::Status::Ready => None,
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("🎬 {title}")).weak());
                if let Some((text, color)) = status {
                    ui.label(RichText::new(text).color(color));
                }
            });
        }
        if let Some(m) = self.media.playback.music_info() {
            let title = self.music_title(m.item);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("♪ Nhạc nền: {title}")).color(theme::p().music));
                if ui
                    .small_button(if m.paused {
                        "Tiếp tục"
                    } else {
                        "Tạm dừng"
                    })
                    .clicked()
                {
                    self.media.playback.toggle_pause_music();
                }
                if ui.small_button("■ Tắt").clicked() {
                    self.media.playback.stop_music();
                }
                let total = m.duration.map(clock).unwrap_or_default();
                ui.label(
                    RichText::new(format!("{} / {total}", clock(m.position)))
                        .monospace()
                        .weak(),
                );
            });
        }
    }

    /// Pen / highlighter / laser on the live preview; the audience sees it at once.
    fn draw_interaction(&mut self, ui: &Ui, resp: &egui::Response, canvas: egui::Rect) {
        self.zoom_gestures(ui, resp, canvas, self.live.tool == Tool::None);
        if !self.live.presenting || self.live.current.is_none() {
            return;
        }
        let content = render::zoomed_rect(canvas, self.live.zoom, self.live.zoom_focus);
        let to_norm = |p: egui::Pos2| render::normalize(content, p);
        match self.live.tool {
            Tool::None => {}
            Tool::Laser => {
                self.live.laser = resp.hover_pos().map(to_norm);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                }
            }
            Tool::Pen | Tool::Highlighter => {
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                }
                if resp.drag_started() {
                    self.live.drawing = Some(Stroke {
                        points: Vec::new(),
                        color: self.live.pen_color,
                        width: 6.0,
                        highlighter: self.live.tool == Tool::Highlighter,
                    });
                }
                if let (Some(s), Some(p)) = (&mut self.live.drawing, resp.interact_pointer_pos()) {
                    let n = to_norm(p);
                    if s.points.last() != Some(&n) {
                        s.points.push(n);
                    }
                }
                if resp.drag_stopped()
                    && let (Some(s), Some(key)) = (
                        self.live.drawing.take(),
                        self.live.strokes_key(&self.show.items),
                    )
                {
                    self.live.strokes.entry(key).or_default().push(s);
                }
            }
        }
    }

    /// Pinch (or ⌘ + scroll) zooms around the pointer; two-finger scroll pans while
    /// zoomed; with `hand`, dragging pans and a double click returns to 100%.
    fn zoom_gestures(&mut self, ui: &Ui, resp: &egui::Response, canvas: egui::Rect, hand: bool) {
        if resp.hovered() {
            let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
            let at = resp
                .hover_pos()
                .map_or(pos2(0.5, 0.5), |p| render::normalize(canvas, p));
            if zoom != 1.0 {
                self.live.zoom_at(zoom, at);
            } else if self.live.zoom > 1.0 && scroll != egui::Vec2::ZERO {
                self.live.pan(scroll / canvas.size());
            }
        }
        if !hand {
            return;
        }
        if self.live.zoom > 1.0 {
            if resp.dragged() {
                self.live.pan(resp.drag_delta() / canvas.size());
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
        }
        if resp.double_clicked() {
            self.live.reset_zoom();
        }
    }

    fn audience_id(&self) -> ViewportId {
        ViewportId::from_hash_of(("audience", self.output))
    }

    /// Sends what the audience sees to phones showing the preview: on every change
    /// (at most ~6 per second) and once a second for clocks and video.
    fn capture_preview(&mut self, ctx: &egui::Context) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.live.current.hash(&mut h);
        self.live.blackout.hash(&mut h);
        self.live.zoom.to_bits().hash(&mut h);
        self.live.zoom_focus.x.to_bits().hash(&mut h);
        self.live.zoom_focus.y.to_bits().hash(&mut h);
        self.live.transition.is_some().hash(&mut h);
        self.live
            .strokes
            .values()
            .map(Vec::len)
            .sum::<usize>()
            .hash(&mut h);
        self.live
            .drawing
            .as_ref()
            .map(|d| d.points.len())
            .hash(&mut h);
        self.live
            .laser
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .hash(&mut h);
        let sig = h.finish();
        // Clocks, video and countdowns change without any input: keep a frame a second.
        ctx.request_repaint_after(Duration::from_secs(1));
        let due = match self.preview_taken {
            None => true,
            Some((at, last)) => {
                let age = at.elapsed();
                (sig != last && age > Duration::from_millis(150)) || age > Duration::from_secs(1)
            }
        };
        if !due {
            return;
        }
        // eframe's glow backend never answers a screenshot of an immediate viewport
        // such as the audience window, so the frame is cut out of the main window's
        // live preview instead: the same picture, drawn by the same code.
        let Some(live) = self.live_canvas else {
            return;
        };
        self.preview_taken = Some((Instant::now(), sig));
        let ppp = ctx.pixels_per_point();
        let area = egui::Rect::from_min_max(
            (live.min.to_vec2() * ppp).to_pos2(),
            (live.max.to_vec2() * ppp).to_pos2(),
        )
        .shrink(1.0);
        let sink = self.remote.preview_sink();
        ctx.send_viewport_cmd_to(
            ViewportId::ROOT,
            ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                sink.send(crate::remote::preview_from_screenshot(&img, Some(area)));
            })),
        );
    }

    /// Name of the playing background track: a music item's title, or the file name
    /// of music attached to a slide ("nhạc (kèm Khai mạc)").
    fn music_title(&self, owner: uuid::Uuid) -> String {
        let Some(item) = self.show.items.iter().find(|i| i.id == owner) else {
            return String::new();
        };
        match &item.music {
            Some(m) if !matches!(item.kind, ItemKind::Audio { .. }) => {
                let name = m
                    .path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("{name} (kèm {})", item.title)
            }
            _ => item.title.clone(),
        }
    }

    fn music_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(320.0);
        ui.set_max_width(340.0);
        if let Some(m) = self.media.playback.music_info() {
            let title = self.music_title(m.item);
            let owner = self.show.items.iter_mut().find(|i| i.id == m.item);
            ui.label(RichText::new(format!("♪ Đang phát: {title}")).color(theme::p().music));
            ui.horizontal(|ui| {
                if ui
                    .button(if m.paused {
                        "Tiếp tục"
                    } else {
                        "Tạm dừng"
                    })
                    .clicked()
                {
                    self.media.playback.toggle_pause_music();
                }
                if ui.button("■ Tắt nhạc").clicked() {
                    self.media.playback.stop_music();
                }
            });
            if let Some(item) = owner {
                let volume = match &mut item.kind {
                    ItemKind::Audio { volume, .. } => Some(volume),
                    _ => item.music.as_mut().map(|m| &mut m.volume),
                };
                if let Some(v) = volume {
                    volume_row(ui, v);
                }
            }
        } else {
            ui.label(RichText::new("Chưa phát nhạc nền.").weak());
        }
        ui.separator();
        if ui
            .button("＋ Chọn bài và phát ngay…")
            .on_hover_text("Thêm bài vào danh sách làm nhạc nền và phát luôn, không đổi màn khán giả (nhạc đón khách, giải lao)")
            .clicked()
        {
            ui.close();
            if let Some(path) = pick_music() {
                let title = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let item = Item::new(title, ItemKind::audio(path.clone()));
                let id = item.id;
                self.insert_items(vec![item]);
                if let Err(e) = self.media.playback.start_music(id, &path) {
                    self.notify(format!("Không phát được nhạc: {e}"));
                }
            }
        }
        let target = self.selected.filter(|&i| {
            self.show.items.get(i).is_some_and(|it| {
                it.is_presentable()
                    && !matches!(it.kind, ItemKind::Audio { .. } | ItemKind::Video { .. })
            })
        });
        let attach = ui
            .add_enabled(
                target.is_some(),
                egui::Button::new("♪ Gắn nhạc vào mục đang chọn…"),
            )
            .on_hover_text("Nhạc bắt đầu khi mục đó được chiếu; chỉnh tiếp ở khung bên phải")
            .on_disabled_hover_text("Chọn một mục (ảnh, PDF, chữ…) trong danh sách trước");
        if attach.clicked() {
            ui.close();
            if let (Some(i), Some(path)) = (target, pick_music()) {
                self.show.items[i].music = Some(ItemMusic::new(path));
            }
        }
        ui.separator();
        ui.label(
            RichText::new(
                "Nhạc và tiếng video phát ra loa đang chọn của máy Mac: loa máy, tai nghe, \
                 loa Bluetooth, hoặc qua HDMI ra máy chiếu/TV. Đổi ở Cài đặt hệ thống › Âm thanh › Đầu ra.",
            )
            .weak(),
        );
        if cfg!(target_os = "macos") && ui.button("Mở cài đặt Âm thanh…").clicked() {
            platform::open_sound_settings();
            ui.close();
        }
    }

    /// Audience window: only the program output, nothing else.
    fn audience_window(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut builder = ViewportBuilder::default()
            .with_title(crate::platform::AUDIENCE_TITLE)
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([320.0, 180.0]);
        let covering = match self.output {
            Output::Window => None,
            Output::Screen(id) => Some(id),
        };
        if let Some(id) = covering {
            builder = builder.with_decorations(false);
            if cfg!(target_os = "macos") {
                // A plain borderless window over the screen, kept there by
                // `platform::cover_display`; no full-screen Space.
                if let Some(d) = self.display(id) {
                    builder = builder
                        .with_position(d.rect.min)
                        .with_inner_size(d.rect.size())
                        .with_resizable(false);
                }
            } else {
                builder = builder.with_monitor(id as usize).with_fullscreen(true);
            }
        }
        let id = self.audience_id();
        let mut actions = Vec::new();
        let mut close = false;
        let mut outer = None;
        ctx.show_viewport_immediate(id, builder, |ui, _class| {
            outer = ui.input(|i| i.viewport().outer_rect);
            let rect = ui.max_rect();
            let canvas = fit_canvas(rect);
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            paint_program(
                ui.painter(),
                canvas,
                &self.show,
                &self.live,
                &mut self.media,
                Audience::Public,
            );
            let resp = ui.allocate_rect(rect, Sense::click_and_drag());
            if resp.hovered() && covering.is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::None);
            }
            // Pinch on the trackpad works here too (e.g. mirrored displays).
            self.zoom_gestures(ui, &resp, canvas, true);
            // Clicker / keyboard while the audience window has focus.
            actions.extend(presenter_keys(ui.ctx()));
            if ui.input(|i| i.key_pressed(Key::Escape) || i.viewport().close_requested()) {
                close = true;
            }
        });
        if covering.is_none()
            && let Some(r) = outer.filter(|r| r.area() > 0.0)
        {
            self.audience_rect = Some(r);
        }
        match covering {
            Some(id) if !crate::platform::cover_display(id) => {
                self.output = Output::Window;
                self.notify("Màn hình chiếu đã ngắt: chuyển sang cửa sổ ứng dụng");
            }
            Some(_) => {}
            None => crate::platform::uncover(),
        }
        if close {
            actions.push(Action::Stop);
        }
        actions
    }

    /// Stage display in its own window (can be dragged to a third screen).
    fn stage_viewport(&mut self, ctx: &egui::Context) {
        let snap = self.snapshot();
        let mut open = true;
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("stage"),
            ViewportBuilder::default()
                .with_title(crate::platform::STAGE_TITLE)
                .with_inner_size([960.0, 600.0]),
            |ui, _| {
                if ui.input(|i| i.viewport().close_requested()) {
                    open = false;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(24.0))
                    .show(ui, |ui| {
                        // the stage display is dark whatever the operator's theme
                        ui.visuals_mut().override_text_color = Some(Color32::WHITE);
                        stage_ui(ui, &snap)
                    });
            },
        );
        self.stage_window = open;
    }

    fn qr_window(&mut self, ctx: &egui::Context) {
        let phones = self.remote.phones();
        if phones > self.phones && self.show_qr {
            self.show_qr = false;
            self.notify("📱 Điện thoại đã kết nối");
        }
        self.phones = phones;
        if !self.show_qr {
            return;
        }
        let Some(url) = self.remote.remote_url() else {
            self.show_qr = false;
            return;
        };
        if self.qr.as_ref().map(|(u, _)| u != &url).unwrap_or(true)
            && let Some(img) = crate::remote::qr_image(&url)
        {
            self.qr = Some((
                url.clone(),
                ctx.load_texture("qr", img, egui::TextureOptions::NEAREST),
            ));
        }
        let stage = self.remote.stage_url().unwrap_or_default();
        let mut open = self.show_qr;
        egui::Window::new("Điều khiển từ điện thoại")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label("Quét mã bằng điện thoại cùng mạng Wi-Fi. Không cần cài ứng dụng.");
                    if let Some((_, tex)) = &self.qr {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(vec2(260.0, 260.0)));
                    }
                    ui.horizontal(|ui| {
                        ui.monospace(&url);
                        if ui.small_button("Chép").clicked() {
                            ui.ctx().copy_text(url.clone());
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new("Màn sân khấu trên iPad / laptop khác:").weak());
                    ui.horizontal(|ui| {
                        ui.monospace(&stage);
                        if ui.small_button("Chép").clicked() {
                            ui.ctx().copy_text(stage.clone());
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Chỉ chạy trong mạng nội bộ. Mã đổi mỗi lần bật Từ xa.")
                            .weak()
                            .small(),
                    );
                });
            });
        self.show_qr = open;
    }

    fn check_updates(&mut self) {
        self.update_window = true;
        self.updater.check();
    }

    /// "Cập nhật DT Show": result of the check, download progress, relaunch.
    fn update_ui(&mut self, ctx: &egui::Context) {
        if !self.update_window {
            return;
        }
        let status = self.updater.status();
        let mut open = true;
        let mut install = None;
        let mut relaunch = None;
        let mut again = false;
        egui::Window::new("Cập nhật DT Show")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(format!("Bản đang dùng: {}", update::CURRENT)).weak());
                ui.add_space(6.0);
                match &status {
                    UpdateStatus::Idle | UpdateStatus::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Đang kiểm tra bản mới…");
                        });
                    }
                    UpdateStatus::UpToDate => {
                        ui.label(RichText::new("✔ Bạn đang dùng bản mới nhất.").strong());
                        again = ui.button("Kiểm tra lại").clicked();
                    }
                    UpdateStatus::NoRelease => {
                        ui.label("Chưa có bản phát hành nào trên GitHub.");
                        again = ui.button("Kiểm tra lại").clicked();
                    }
                    UpdateStatus::Available(r) => {
                        ui.label(
                            RichText::new(format!("Có bản mới: {}", r.version))
                                .strong()
                                .size(16.0),
                        );
                        if !r.notes.is_empty() {
                            egui::ScrollArea::vertical()
                                .max_height(180.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(update::plain_notes(&r.notes)).size(12.5),
                                    );
                                });
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let label = if cfg!(target_os = "macos") {
                                "⬇ Cập nhật ngay"
                            } else {
                                "Mở trang tải về"
                            };
                            if ui
                                .add(egui::Button::new(
                                    RichText::new(label).strong().color(Color32::WHITE),
                                ).fill(theme::p().live))
                                .clicked()
                            {
                                install = Some(r.clone());
                            }
                            if ui.button("Xem trên GitHub").clicked() {
                                update::open(&r.page);
                            }
                        });
                        ui.label(
                            RichText::new(
                                "Tải về rồi thay ứng dụng; chương trình đang mở không bị ảnh hưởng.",
                            )
                            .small()
                            .weak(),
                        );
                    }
                    UpdateStatus::Downloading {
                        version,
                        done,
                        total,
                    } => {
                        ui.label(format!("Đang tải bản {version}…"));
                        let frac = if *total > 0 {
                            *done as f32 / *total as f32
                        } else {
                            0.0
                        };
                        ui.add(egui::ProgressBar::new(frac).show_percentage());
                    }
                    UpdateStatus::Installing(version) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("Đang cài bản {version}…"));
                        });
                    }
                    UpdateStatus::Installed { version, app } => {
                        ui.label(
                            RichText::new(format!("✔ Đã cài bản {version}."))
                                .strong()
                                .size(16.0),
                        );
                        ui.label("Khởi động lại DT Show để dùng bản mới.");
                        let presenting = self.live.presenting;
                        let resp = ui.add_enabled(
                            !presenting,
                            egui::Button::new(
                                RichText::new("Khởi động lại").strong().color(Color32::WHITE),
                            )
                            .fill(theme::p().live),
                        );
                        if presenting {
                            ui.label(
                                RichText::new("Đang trình chiếu: dừng chiếu trước khi khởi động lại.")
                                    .small()
                                    .color(theme::p().warn),
                            );
                        }
                        if resp.clicked() {
                            relaunch = Some(app.clone());
                        }
                    }
                    UpdateStatus::Manual(msg) => {
                        ui.label(msg);
                    }
                    UpdateStatus::Failed(e) => {
                        ui.label(
                            RichText::new(format!("Không cập nhật được: {e}"))
                                .color(theme::p().danger),
                        );
                        ui.horizontal(|ui| {
                            again = ui.button("Thử lại").clicked();
                            if ui.button("Mở trang tải về").clicked() {
                                update::open(&format!(
                                    "https://github.com/{}/releases/latest",
                                    update::REPO
                                ));
                            }
                        });
                    }
                }
            });
        if !open && !self.updater.busy() {
            self.update_window = false;
        }
        if again {
            self.updater.check();
        }
        if let Some(r) = install {
            self.updater.install(r);
        }
        if let Some(app) = relaunch {
            update::relaunch_after_quit(&app);
            self.request_file_action(PendingFileAction::Quit, ctx);
        }
    }

    fn window_picker_ui(&mut self, ctx: &egui::Context) {
        let Some(mut picker) = self.window_picker.take() else {
            return;
        };
        if picker.listed.elapsed() > Duration::from_secs(2) {
            picker.open = capture::windows();
            picker.listed = Instant::now();
            let open = &picker.open;
            picker.chosen.retain(|id| open.iter().any(|w| w.id == *id));
        }
        let mut keep = true;
        let mut add: Option<bool> = None; // Some(true): one item per window
        let c = theme::p();
        egui::Window::new("Chọn cửa sổ để chiếu")
            .collapsible(false)
            .resizable(false)
            .default_width(620.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Chọn một hoặc nhiều cửa sổ. Khán giả thấy chúng trực tiếp, \
                         xếp cạnh nhau; bạn vẫn dùng chúng bình thường.",
                    )
                    .color(c.text_weak),
                );
                if !capture::access() {
                    ui.add_space(4.0);
                    theme::card()
                        .fill(theme::tint(c.warn, 0.14))
                        .stroke(egui::Stroke::new(1.0, c.warn))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(
                                    "macOS cần quyền Ghi màn hình để DT Show thấy tên và hình \
                                     các cửa sổ: Cài đặt hệ thống › Quyền riêng tư & Bảo mật › \
                                     Ghi màn hình và âm thanh hệ thống, bật DT Show rồi mở lại DT Show.",
                                )
                                .color(c.text),
                            );
                            if ui.add(theme::filled("Cấp quyền Ghi màn hình…", c.warn)).clicked() {
                                capture::request_access();
                            }
                        });
                }
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if picker.open.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Không thấy cửa sổ nào đang mở")
                                        .size(16.0)
                                        .color(c.text_weak),
                                );
                            });
                            ui.add_space(20.0);
                        }
                        for w in &picker.open {
                            let pos = picker.chosen.iter().position(|id| *id == w.id);
                            let on = pos.is_some();
                            let frame = theme::card()
                                .inner_margin(egui::Margin::same(8))
                                .fill(if on { c.accent_soft } else { c.surface })
                                .stroke(egui::Stroke::new(
                                    if on { 2.0 } else { 1.0 },
                                    if on { c.accent } else { c.border },
                                ));
                            let resp = frame
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            vec2(128.0, 80.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(rect, 8.0, c.surface_alt);
                                        if let Some(tex) =
                                            self.media.windows.texture(&w.to_ref(), false)
                                        {
                                            let img = tex.resolution_vec2();
                                            let k = (rect.width() / img.x)
                                                .min(rect.height() / img.y);
                                            let dest =
                                                egui::Rect::from_center_size(rect.center(), img * k);
                                            ui.painter().image(
                                                tex.id(),
                                                dest,
                                                egui::Rect::from_min_max(
                                                    pos2(0.0, 0.0),
                                                    pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        }
                                        ui.vertical(|ui| {
                                            ui.add_space(8.0);
                                            ui.label(RichText::new(&w.app).strong().size(15.0));
                                            let title = if w.title.is_empty() {
                                                "(không rõ tên cửa sổ)"
                                            } else {
                                                &w.title
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(title).color(c.text_weak),
                                                )
                                                .truncate(),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if let Some(i) = pos {
                                                    let (r, _) = ui.allocate_exact_size(
                                                        vec2(28.0, 28.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(
                                                        r.center(),
                                                        13.0,
                                                        c.accent,
                                                    );
                                                    ui.painter().text(
                                                        r.center(),
                                                        Align2::CENTER_CENTER,
                                                        (i + 1).to_string(),
                                                        FontId::proportional(14.0),
                                                        Color32::WHITE,
                                                    );
                                                }
                                            },
                                        );
                                    });
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if resp.clicked() {
                                match pos {
                                    Some(i) => {
                                        picker.chosen.remove(i);
                                    }
                                    None => picker.chosen.push(w.id),
                                }
                            }
                            ui.add_space(4.0);
                        }
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Huỷ").clicked() {
                        keep = false;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let n = picker.chosen.len();
                        let main = match (picker.target, n) {
                            (Some(_), _) => format!("Thêm {n} cửa sổ vào mục"),
                            (None, 0 | 1) => "Thêm vào danh sách".to_string(),
                            (None, _) => format!("Ghép {n} cửa sổ thành 1 mục"),
                        };
                        if ui
                            .add_enabled(n > 0, theme::filled(main, c.accent))
                            .clicked()
                        {
                            add = Some(false);
                        }
                        if picker.target.is_none()
                            && n > 1
                            && ui.button(format!("Thêm {n} mục riêng")).clicked()
                        {
                            add = Some(true);
                        }
                    });
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            keep = false;
        }
        if let Some(separate) = add {
            let refs: Vec<WindowRef> = picker
                .chosen
                .iter()
                .filter_map(|id| picker.open.iter().find(|w| w.id == *id))
                .map(WindowInfo::to_ref)
                .collect();
            let windows_item = |windows: Vec<WindowRef>| {
                Item::new(
                    windows_title(&windows),
                    ItemKind::Windows {
                        windows,
                        fit: Fit::Contain,
                        background: [16, 18, 28],
                    },
                )
            };
            match picker.target {
                Some(id) => {
                    if let Some(item) = self.show.items.iter_mut().find(|i| i.id == id)
                        && let ItemKind::Windows { windows, .. } = &mut item.kind
                    {
                        for r in refs {
                            if !windows.contains(&r) {
                                windows.push(r);
                            }
                        }
                    }
                }
                None if separate => {
                    let items = refs.into_iter().map(|r| windows_item(vec![r])).collect();
                    self.insert_items(items);
                }
                None => self.insert_items(vec![windows_item(refs)]),
            }
            keep = false;
        }
        if keep {
            self.window_picker = Some(picker);
        }
    }

    fn discard_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm_discard.clone() else {
            return;
        };
        let mut choice: Option<u8> = None;
        egui::Modal::new(egui::Id::unique("discard")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("Lưu thay đổi?");
            ui.label("Chương trình có thay đổi chưa lưu.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Lưu").clicked() {
                    choice = Some(0);
                }
                if ui.button("Không lưu").clicked() {
                    choice = Some(1);
                }
                if ui.button("Huỷ").clicked() {
                    choice = Some(2);
                }
            });
        });
        match choice {
            Some(0) => {
                self.confirm_discard = None;
                if self.save(false) {
                    self.run_file_action(action, ctx);
                }
            }
            Some(1) => {
                self.confirm_discard = None;
                self.saved_show = self.show.clone();
                self.run_file_action(action, ctx);
            }
            Some(_) => self.confirm_discard = None,
            None => {}
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = &self.toast else { return };
        if at.elapsed() > Duration::from_secs(4) {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -80.0])
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(msg.as_str()));
            });
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

fn stage_ui(ui: &mut Ui, s: &Snapshot) {
    let (label, value, color) = match (&s.remaining, s.remaining_secs) {
        (Some(r), Some(secs)) => (
            "CÒN LẠI",
            r.clone(),
            if secs <= 10 {
                Color32::from_rgb(235, 70, 70)
            } else if secs <= 30 {
                Color32::from_rgb(242, 182, 50)
            } else {
                Color32::WHITE
            },
        ),
        _ => ("ĐÃ CHIẾU MỤC NÀY", s.item_elapsed.clone(), Color32::WHITE),
    };
    let big = |t: String| RichText::new(t).monospace().size(84.0).strong();
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("GIỜ").color(Color32::GRAY));
                ui.label(big(chrono::Local::now().format("%H:%M").to_string()));
            });
        },
        |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                ui.label(RichText::new(label).color(Color32::GRAY));
                ui.label(big(value).color(color));
            });
        },
    );
    ui.add_space(8.0);
    let cur = if s.blackout {
        "Màn đen".to_string()
    } else {
        s.current
            .as_ref()
            .map(|c| match &c.step {
                Some(st) => format!("{} · {st}", c.title),
                None => c.title.clone(),
            })
            .unwrap_or_else(|| "Chưa bắt đầu".into())
    };
    ui.label(RichText::new(cur).size(34.0).strong().color(Color32::WHITE));
    ui.label(
        RichText::new(format!(
            "Kế tiếp: {}",
            s.next
                .as_ref()
                .map(|n| n.title.as_str())
                .unwrap_or("Hết danh sách")
        ))
        .size(22.0)
        .color(Color32::GRAY),
    );
    ui.separator();
    let msg_h = if s.stage_message.is_empty() {
        0.0
    } else {
        90.0
    };
    egui::ScrollArea::vertical()
        .max_height(ui.available_height() - msg_h)
        .show(ui, |ui| {
            if let Some(c) = &s.current {
                ui.label(RichText::new(&c.notes).size(28.0).color(Color32::WHITE));
            }
        });
    if !s.stage_message.is_empty() {
        egui::Frame::new()
            .fill(Color32::from_rgb(255, 214, 10))
            .corner_radius(10.0)
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(&s.stage_message)
                            .size(44.0)
                            .strong()
                            .color(Color32::BLACK),
                    );
                });
            });
    }
}

fn path_row(ui: &mut Ui, path: &mut PathBuf, reload: &mut Option<PathBuf>) {
    // Buttons first from the right, then the name in the room left, cut with "…":
    // a row as wide as the panel never widens it.
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("⟳").on_hover_text("Nạp lại tệp").clicked() {
                *reload = Some(path.clone());
            }
            if ui.small_button("Đổi…").clicked() {
                let picked = if path.is_dir() {
                    rfd::FileDialog::new().pick_folder()
                } else {
                    rfd::FileDialog::new().pick_file()
                };
                if let Some(p) = picked {
                    *path = p;
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ui.add(egui::Label::new(RichText::new(name).monospace()).truncate())
                    .on_hover_text(path.display().to_string());
            });
        });
    });
}

fn volume_row(ui: &mut Ui, volume: &mut f32) {
    ui.horizontal(|ui| {
        ui.label("Âm lượng:");
        let mut pct = (*volume * 100.0).round();
        if ui
            .add(
                egui::Slider::new(&mut pct, 0.0..=100.0)
                    .suffix(" %")
                    .fixed_decimals(0),
            )
            .changed()
        {
            *volume = pct / 100.0;
        }
    });
}

/// Duration (and errors) of a video or audio file.
fn media_info_row(ui: &mut Ui, media: &mut Media, path: &std::path::Path) {
    let duration = media.duration(path);
    let error = media
        .error(&crate::media::MediaKey::probe(path))
        .map(str::to_owned);
    let text = match (duration, error) {
        (Some(d), _) => format!("Thời lượng {}", format_duration(Duration::from_secs_f64(d))),
        (None, Some(e)) => e,
        (None, None) => "Đang đọc tệp…".into(),
    };
    ui.label(RichText::new(text).weak());
}

fn fit_row(ui: &mut Ui, fit: &mut Fit) {
    ui.horizontal(|ui| {
        ui.label("Khung:");
        ui.selectable_value(fit, Fit::Contain, "Vừa khung");
        ui.selectable_value(fit, Fit::Cover, "Phủ kín");
    });
}

fn pick_music() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Nhạc", AUDIO_EXTENSIONS)
        .pick_file()
}

/// "Nhạc kèm" in the inspector: a track that starts when the item goes live.
fn music_attach_ui(ui: &mut Ui, music: &mut Option<ItemMusic>) {
    ui.label(RichText::new("♪ Nhạc kèm").strong());
    let Some(m) = music else {
        if ui
            .button("Chọn nhạc…")
            .on_hover_text("Nhạc bắt đầu khi mục này được chiếu, ví dụ nhạc nền cho slide ảnh")
            .clicked()
            && let Some(p) = pick_music()
        {
            *music = Some(ItemMusic::new(p));
        }
        return;
    };
    let mut remove = false;
    ui.horizontal(|ui| {
        let name = m
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ui.label(RichText::new(truncate(&name, 28)).color(theme::p().music))
            .on_hover_text(m.path.display().to_string());
        if ui.small_button("Đổi…").clicked()
            && let Some(p) = pick_music()
        {
            m.path = p;
        }
        if ui.small_button("Bỏ").clicked() {
            remove = true;
        }
    });
    volume_row(ui, &mut m.volume);
    ui.checkbox(&mut m.looping, "Lặp lại");
    ui.checkbox(&mut m.keep_playing, "Phát tiếp khi sang mục sau")
        .on_hover_text("Tắt: nhạc nhỏ dần rồi dừng khi chuyển khỏi mục này");
    if remove {
        *music = None;
    }
}

/// Shortens `s` to `max` characters with an ellipsis.
/// The app's mark and name at the left of the top bar.
fn brand(ui: &mut Ui) {
    let c = theme::p();
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    ui.painter().rect_filled(rect, 10.0, c.accent);
    ui.painter().text(
        rect.center() + vec2(1.5, 0.0),
        Align2::CENTER_CENTER,
        "▶",
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    ui.label(RichText::new("DT Show").size(17.0).strong());
}

/// One playlist entry, painted as a card.
struct ItemRow<'a> {
    color: Color32,
    icon: &'a str,
    number: usize,
    title: &'a str,
    kind: &'a str,
    selected: bool,
    live: bool,
    badge: Option<(&'a str, Color32)>,
}

/// A text laid out on one line, cut with "…" at `width`.
fn one_line(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_string(),
        FontId::proportional(size),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    ui.painter().layout_job(job)
}

/// A playlist item: a white card with the kind's colored disc, number, title and
/// kind, tinted in the kind's color when selected, outlined in red while live.
fn item_row(ui: &mut Ui, row: ItemRow) -> egui::Response {
    let c = theme::p();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    let fill = if row.selected {
        theme::tint(row.color, if c.dark { 0.28 } else { 0.13 })
    } else if resp.hovered() {
        c.surface_alt
    } else {
        c.surface
    };
    let stroke = if row.live {
        egui::Stroke::new(2.0, c.live)
    } else if row.selected {
        egui::Stroke::new(1.5, row.color)
    } else {
        egui::Stroke::new(1.0, c.border)
    };
    let p = ui.painter();
    p.rect(rect, 11.0, fill, stroke, egui::StrokeKind::Inside);
    let disc = pos2(rect.left() + 22.0, rect.center().y);
    p.circle_filled(disc, 14.0, row.color);
    p.text(
        disc,
        Align2::CENTER_CENTER,
        row.icon,
        FontId::proportional(13.0),
        theme::on(row.color),
    );
    let mut right = rect.right() - 10.0;
    if let Some((text, color)) = row.badge {
        let g = ui.painter().layout_no_wrap(
            text.to_string(),
            FontId::proportional(10.5),
            if row.live { Color32::WHITE } else { color },
        );
        let pill = egui::Rect::from_min_size(
            pos2(right - g.size().x - 14.0, rect.center().y - 10.0),
            vec2(g.size().x + 14.0, 20.0),
        );
        let p = ui.painter();
        p.rect_filled(
            pill,
            10.0,
            if row.live {
                color
            } else {
                theme::tint(color, 0.16)
            },
        );
        p.galley(pill.center() - g.size() / 2.0, g, color);
        right = pill.left() - 6.0;
    }
    let left = disc.x + 22.0;
    let width = right - left;
    let title = one_line(
        ui,
        &format!("{}. {}", row.number, row.title),
        14.0,
        if row.live { c.live } else { c.text },
        width,
    );
    let kind = one_line(ui, row.kind, 11.0, c.text_weak, width);
    let p = ui.painter();
    p.galley(pos2(left, rect.top() + 6.0), title, c.text);
    p.galley(pos2(left, rect.top() + 26.0), kind, c.text_weak);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A playlist section: a colored header like a board column's.
fn section_row(ui: &mut Ui, title: &str, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let fill = if resp.hovered() {
        color.gamma_multiply(0.9)
    } else {
        color
    };
    ui.painter().rect_filled(rect, 10.0, fill);
    let g = one_line(
        ui,
        &title.to_uppercase(),
        13.5,
        theme::on(color),
        rect.width() - 24.0,
    );
    ui.painter().galley(
        pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0),
        g,
        theme::on(color),
    );
    resp
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn sanitize_file_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let t = cleaned.trim();
    if t.is_empty() {
        "chuong-trinh".into()
    } else {
        t.into()
    }
}

/// Embeds Inter (OFL) as the primary font: full Vietnamese coverage and identical
/// output on every projector machine. egui's default fonts and system fonts remain
/// as fallbacks for symbols.
fn install_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    // No bundled default fonts: Inter (Latin + Vietnamese subset) for the UI, the
    // system's monospace font for timers, and the OS font fallback for anything else
    // (emoji, symbols, other scripts).
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "inter".into(),
        std::sync::Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-Subset.otf"
        ))),
    );
    let mono = system_monospace_font();
    if let Some(data) = mono {
        fonts
            .font_data
            .insert("mono".into(), std::sync::Arc::new(data));
    }
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["inter".into()]);
    let mut mono_family = Vec::new();
    if fonts.font_data.contains_key("mono") {
        mono_family.push("mono".into());
    }
    mono_family.push("inter".into());
    fonts.families.insert(FontFamily::Monospace, mono_family);
    ctx.set_fonts(fonts);
}

/// A fixed-width system font, so running clocks do not jitter. Read at startup
/// instead of bundled: every Mac has Menlo.
fn system_monospace_font() -> Option<egui::FontData> {
    const CANDIDATES: [(&str, u32); 4] = [
        ("/System/Library/Fonts/Menlo.ttc", 0),
        ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 0),
        ("/usr/share/fonts/TTF/DejaVuSansMono.ttf", 0),
        ("C:\\Windows\\Fonts\\consola.ttf", 0),
    ];
    CANDIDATES.iter().find_map(|(path, index)| {
        let bytes = std::fs::read(path).ok()?;
        let mut data = egui::FontData::from_owned(bytes);
        data.index = *index;
        Some(data)
    })
}
