//! Operator window, audience window and stage display.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, CursorIcon, FontId, Key, Layout, Modifiers, RichText, Sense,
    TextureHandle, Ui, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};

use crate::live::{Live, Stroke, Tool, format_duration, format_remaining};
use crate::media::Media;
use crate::model::{
    Corner, Cursor, FILE_EXTENSION, Fit, Item, ItemKind, Show, TransitionKind, first_presentable,
    next_cursor, prev_cursor, step_count,
};
use crate::platform::{self, MenuAction, NativeMenu, SHORTCUT};
use crate::remote::{ItemInfo, ListEntry, RemoteCmd, RemoteServer, Snapshot};
use crate::render::{self, Audience, fit_canvas, paint_item, paint_program, preview_frame};

const LIVE_RED: Color32 = Color32::from_rgb(232, 60, 50);
const NEXT_GREEN: Color32 = Color32::from_rgb(60, 190, 110);
const MUSIC_BLUE: Color32 = Color32::from_rgb(90, 160, 255);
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
}

pub struct DtShowApp {
    show: Show,
    file: Option<PathBuf>,
    saved_show: Show,
    live: Live,
    media: Media,
    remote: RemoteServer,
    selected: Option<usize>,
    /// Monitor index for the audience window (OS order; 1 = second display).
    audience_monitor: usize,
    audience_fullscreen: bool,
    stage_window: bool,
    show_qr: bool,
    qr: Option<(String, TextureHandle)>,
    toast: Option<(String, Instant)>,
    confirm_discard: Option<PendingFileAction>,
    native_menu: NativeMenu,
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
        ctx.set_theme(egui::Theme::Dark);
        install_fonts(ctx);
        ctx.global_style_mut(|s| {
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(10.0, 5.0);
        });
        let mut app = Self {
            show: Show::default(),
            file: None,
            saved_show: Show::default(),
            live: Live::default(),
            media: Media::new(ctx),
            remote: RemoteServer::new(ctx),
            selected: None,
            audience_monitor: 1,
            audience_fullscreen: true,
            stage_window: false,
            show_qr: false,
            qr: None,
            toast: None,
            confirm_discard: None,
            native_menu: NativeMenu::new(ctx),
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
        let items: Vec<Item> = media.iter().filter_map(|p| Item::from_path(p)).collect();
        self.insert_items(items);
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

    fn pages(&self) -> impl Fn(&Item) -> Option<usize> + '_ {
        |item| match &item.kind {
            ItemKind::Pdf { path } => self.media.page_count(path),
            _ => None,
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
        self.live.presenting = false;
        self.live.current = None;
        self.live.transition = None;
        self.live.show_started = None;
    }

    fn apply(&mut self, action: Action) {
        match action {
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
                } else {
                    self.start_presenting()
                }
            }
            Action::Stop => self.stop_presenting(),
            Action::MediaPlayPause => self.media.playback.toggle_pause_main(),
            Action::StopMusic => self.media.playback.stop_music(),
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
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("Ảnh, PDF, video và nhạc", &crate::model::MEDIA_EXTENSIONS)
            .pick_files()
        {
            let items: Vec<Item> = paths.iter().filter_map(|p| Item::from_path(p)).collect();
            self.insert_items(items);
        }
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
        let mut skipped = 0;
        let items: Vec<Item> = dropped
            .iter()
            .filter_map(|p| {
                let it = Item::from_path(p);
                skipped += usize::from(it.is_none());
                it
            })
            .collect();
        self.insert_items(items);
        if skipped > 0 {
            self.notify(format!(
                "Bỏ qua {skipped} tệp không hỗ trợ (hiện nhận ảnh, PDF và thư mục ảnh)."
            ));
        }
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
            let steps = step_count(item, self.pages()(item));
            Some(ItemInfo {
                title: item.title.clone(),
                kind: item.kind.label().into(),
                notes: item.notes.clone(),
                step: (steps > 1).then(|| format!("Trang {}/{}", c.step + 1, steps)),
            })
        };
        let remaining = self.remaining();
        let media = self.media.playback.main_info();
        let music = self.media.playback.music_info().and_then(|m| {
            let item = items.iter().find(|i| i.id == m.item)?;
            Some(if m.paused {
                format!("{} (tạm dừng)", item.title)
            } else {
                item.title.clone()
            })
        });
        Snapshot {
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
        v
    })
}

impl eframe::App for DtShowApp {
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
        egui::CentralPanel::default().show(ui, |ui| self.center(ui));

        if self.live.presenting {
            actions.extend(self.audience_window(&ctx));
        }
        if self.stage_window {
            self.stage_viewport(&ctx);
        }
        self.qr_window(&ctx);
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
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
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
                    ("■ Dừng chiếu", Color32::from_rgb(90, 90, 96))
                } else {
                    ("▶ Bắt đầu chiếu", LIVE_RED)
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                            .fill(color),
                    )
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

                ui.separator();
                ui.label("Màn khán giả:");
                egui::ComboBox::from_id_salt("monitor")
                    .selected_text(format!("Màn hình {}", self.audience_monitor + 1))
                    .show_ui(ui, |ui| {
                        for m in 0..4 {
                            ui.selectable_value(
                                &mut self.audience_monitor,
                                m,
                                format!("Màn hình {}", m + 1),
                            );
                        }
                    });
                ui.checkbox(&mut self.audience_fullscreen, "Toàn màn hình");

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
            ui.add_space(2.0);
        });
    }

    fn bottom_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let big = |t: &str| egui::Button::new(RichText::new(t).size(20.0).strong()).min_size(vec2(150.0, 44.0));
                if ui.add(big("◀  Trước")).on_hover_text("← / PageUp").clicked() {
                    actions.push(Action::Prev);
                }
                if ui
                    .add(big("Kế  ▶").fill(Color32::from_rgb(200, 70, 40)))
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
                        Color32::from_rgb(235, 70, 70)
                    } else if secs <= 30 {
                        Color32::from_rgb(242, 182, 50)
                    } else {
                        Color32::WHITE
                    };
                    ui.label(RichText::new(format!("Còn {}", format_remaining(rem))).monospace().size(22.0).color(color));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("Kéo ảnh, PDF, video, nhạc vào cửa sổ để thêm  ·  → Kế  ·  ← Trước  ·  B Màn đen  ·  K Dừng/phát video  ·  F5 Chiếu")
                            .weak()
                            .small(),
                    );
                });
            });
            ui.add_space(4.0);
        });
    }

    fn playlist_panel(&mut self, ui: &mut Ui, _ctx: &egui::Context) {
        egui::Panel::left("playlist").resizable(true).default_size(300.0).size_range(220.0..=460.0).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("Danh sách chiếu");
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("＋ Tệp…").on_hover_text("Ảnh, PDF, video, nhạc").clicked() {
                    self.add_files_dialog();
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
                        ui.label(RichText::new("Kéo ảnh, PDF, video, nhạc hoặc thư mục ảnh vào đây,\nhoặc dùng các nút ＋ ở trên.").weak());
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
                            ui.label(RichText::new("⠿").weak().size(16.0)).on_hover_cursor(CursorIcon::Grab)
                        });
                        let mut text = if is_section {
                            RichText::new(item.title.to_uppercase()).strong()
                        } else {
                            RichText::new(format!("{number:>2}. {}  {}", item.kind.icon(), item.title))
                        };
                        if let ItemKind::Section { color } = item.kind {
                            text = text.color(Color32::from_rgb(color[0], color[1], color[2]));
                        }
                        if live_index == Some(idx) {
                            text = text.color(LIVE_RED).strong();
                        }
                        let badge = if live_index == Some(idx) {
                            RichText::new("● ĐANG CHIẾU").small().color(LIVE_RED)
                        } else if next_index == Some(idx) && self.live.presenting {
                            RichText::new("KẾ TIẾP").small().color(NEXT_GREEN)
                        } else if music_item == Some(item.id) {
                            RichText::new("♪ ĐANG PHÁT").small().color(MUSIC_BLUE)
                        } else {
                            RichText::new("")
                        };
                        let resp = ui.add(
                            egui::Button::selectable(self.selected == Some(idx), text)
                                .right_text(badge)
                                .truncate()
                                .min_size(vec2(ui.available_width(), 24.0)),
                        );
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
                        ui.painter().hline(r.x_range(), y, egui::Stroke::new(2.0, Color32::from_rgb(232, 74, 39)));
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
                self.go_live(i);
            }
        });
    }

    fn inspector_panel(&mut self, ui: &mut Ui) {
        egui::Panel::right("inspector")
            .resizable(true)
            .default_size(320.0)
            .size_range(260.0..=480.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(6.0);
                        self.item_inspector(ui);
                        ui.add_space(10.0);
                        ui.separator();
                        self.stage_controls(ui);
                        ui.separator();
                        self.overlay_controls(ui);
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
                ItemKind::Pdf { path } => {
                    path_row(ui, path, &mut reload);
                    match self.media.page_count(path) {
                        Some(n) => {
                            ui.label(RichText::new(format!("{n} trang · phím Kế lật trang")).weak())
                        }
                        None => ui.label(RichText::new("Đang đọc số trang…").weak()),
                    };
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
                    .button(RichText::new("Xoá").color(Color32::from_rgb(235, 90, 90)))
                    .clicked()
                {
                    delete = true;
                }
            });
        }
        if let Some(p) = reload {
            self.media.invalidate(&p);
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
            self.go_live(idx);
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
            ui.label(RichText::new("ĐANG CHIẾU").strong().color(LIVE_RED));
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
                if self.live.pen_color == c {
                    ui.painter().circle_stroke(
                        rect.center(),
                        9.0,
                        egui::Stroke::new(1.5, Color32::WHITE),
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
            ui.label("Phóng to");
            ui.add(egui::Slider::new(&mut self.live.zoom, 1.0..=3.0).show_value(false))
                .on_hover_text("Hoặc Ctrl + cuộn chuột trên khung");
            ui.label(format!("{:.0}%", self.live.zoom * 100.0));
        });

        ui.add_space(4.0);
        // Ignore toolbar overflow: lay out inside the panel's real area only.
        let avail = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        let next_w = (avail.width() * 0.32).clamp(180.0, 420.0);
        let live_outer =
            egui::Rect::from_min_max(avail.min, pos2(avail.max.x - next_w - 12.0, avail.max.y));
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
                LIVE_RED
            } else {
                Color32::from_gray(70)
            },
        );
        if !self.live.presenting {
            ui.painter().text(
                live_canvas.center(),
                Align2::CENTER_CENTER,
                "Chưa chiếu — bấm ▶ Bắt đầu chiếu (F5)",
                FontId::proportional(18.0),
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
        self.draw_interaction(ui, &resp, live_canvas);

        // Video / sound transport under the live preview.
        let bar = egui::Rect::from_min_max(
            pos2(live_canvas.min.x, live_canvas.max.y + 8.0),
            pos2(live_canvas.max.x, avail.max.y),
        );
        if bar.height() > 24.0 {
            let mut bar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar)
                    .layout(Layout::top_down(Align::Min)),
            );
            self.media_bar(&mut bar_ui);
        }

        // Right column: next item + notes.
        let side = egui::Rect::from_min_max(pos2(live_outer.max.x + 12.0, avail.min.y), avail.max);
        let mut side_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(side)
                .layout(Layout::top_down(Align::Min)),
        );
        side_ui.label(RichText::new("KẾ TIẾP").strong().color(NEXT_GREEN));
        let next_rect = egui::Rect::from_min_size(
            side_ui.cursor().min,
            vec2(side.width(), side.width() * 9.0 / 16.0),
        );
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
                let steps = step_count(item, self.pages()(item));
                let title = if steps > 1 {
                    format!("{} · trang {}/{}", item.title, c.step + 1, steps)
                } else {
                    item.title.clone()
                };
                side_ui.label(RichText::new(title).strong());
            }
            None => {
                side_ui.painter().text(
                    next_rect.center(),
                    Align2::CENTER_CENTER,
                    "Hết danh sách",
                    FontId::proportional(14.0),
                    Color32::from_gray(140),
                );
            }
        }
        preview_frame(side_ui.painter(), next_rect, NEXT_GREEN);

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
                crate::playback::Status::Loading => Some(("Đang mở…".to_string(), Color32::GRAY)),
                crate::playback::Status::Failed(e) => {
                    Some((format!("Lỗi: {e}"), Color32::from_rgb(235, 90, 90)))
                }
                crate::playback::Status::Ready if m.finished => {
                    Some(("Đã phát hết".to_string(), Color32::GRAY))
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
            let title = title_of(m.item);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("♪ Nhạc nền: {title}")).color(MUSIC_BLUE));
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
        // Ctrl + scroll (or pinch) zooms around the pointer.
        if resp.hovered() {
            let zoom = ui.input(|i| i.zoom_delta());
            if zoom != 1.0 {
                if let Some(p) = resp.hover_pos() {
                    self.live.zoom_center = render::normalize(canvas, p);
                }
                self.live.zoom = (self.live.zoom * zoom).clamp(1.0, 3.0);
            }
        }
        if !self.live.presenting || self.live.current.is_none() {
            return;
        }
        let content = render::zoomed_rect(canvas, self.live.zoom, self.live.zoom_center);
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

    /// Audience window: only the program output, nothing else.
    fn audience_window(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut builder = ViewportBuilder::default()
            .with_title("DT Show — Khán giả")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([320.0, 180.0]);
        if self.audience_fullscreen {
            builder = builder
                .with_monitor(self.audience_monitor)
                .with_fullscreen(true)
                .with_decorations(false);
        }
        let id =
            ViewportId::from_hash_of(("audience", self.audience_monitor, self.audience_fullscreen));
        let mut actions = Vec::new();
        let mut close = false;
        ctx.show_viewport_immediate(id, builder, |ui, _class| {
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
            let resp = ui.allocate_rect(rect, Sense::click());
            if resp.hovered() && self.audience_fullscreen {
                ui.ctx().set_cursor_icon(CursorIcon::None);
            }
            // Clicker / keyboard while the audience window has focus.
            actions.extend(presenter_keys(ui.ctx()));
            if ui.input(|i| i.key_pressed(Key::Escape) || i.viewport().close_requested()) {
                close = true;
            }
        });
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
                .with_title("DT Show — Màn sân khấu")
                .with_inner_size([960.0, 600.0]),
            |ui, _| {
                if ui.input(|i| i.viewport().close_requested()) {
                    open = false;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(24.0))
                    .show(ui, |ui| stage_ui(ui, &snap));
            },
        );
        self.stage_window = open;
    }

    fn qr_window(&mut self, ctx: &egui::Context) {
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
    ui.horizontal(|ui| {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ui.label(RichText::new(name).monospace())
            .on_hover_text(path.display().to_string());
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
        if ui.small_button("⟳").on_hover_text("Nạp lại tệp").clicked() {
            *reload = Some(path.clone());
        }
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
