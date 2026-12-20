//! Platform integration. On macOS: native menu bar, Finder "open document"
//! events and Dock / Cmd+Q quit handling. Elsewhere these are no-ops.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// Commands coming from the native menu bar.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    New,
    Open,
    Save,
    SaveAs,
    StartStop,
    Black,
    Next,
    Prev,
    Remote,
    Stage,
}

static OPENED_FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static HAS_UNSAVED_CHANGES: AtomicBool = AtomicBool::new(false);
static REPAINT: OnceLock<egui::Context> = OnceLock::new();

fn wake_ui() {
    if let Some(ctx) = REPAINT.get() {
        ctx.request_repaint();
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn push_opened_file(path: PathBuf) {
    if let Ok(mut files) = OPENED_FILES.lock() {
        files.push(path);
    }
    wake_ui();
}

/// Files the OS asked us to open (double-click in Finder, drop on the Dock icon).
pub fn take_opened_files() -> Vec<PathBuf> {
    OPENED_FILES
        .lock()
        .map(|mut f| std::mem::take(&mut *f))
        .unwrap_or_default()
}

/// Whether the OS asked the app to quit (Dock menu, Cmd+Q, logout) while there
/// were unsaved changes. The app then asks the user before closing.
pub fn take_quit_request() -> bool {
    QUIT_REQUESTED.swap(false, Ordering::SeqCst)
}

/// Tells the quit handler whether quitting right away would lose work.
pub fn set_unsaved_changes(dirty: bool) {
    HAS_UNSAVED_CHANGES.store(dirty, Ordering::SeqCst);
}

/// Call at the very start of `main`, before the event loop exists, so a
/// document opened from Finder at launch is not missed.
pub fn install_early() {
    #[cfg(target_os = "macos")]
    mac::install_app_delegate();
}

/// Command-line arguments that name a file to open. macOS may pass a
/// `-psn_…` process serial number when launched from Finder; ignore it.
pub fn file_from_args() -> Option<PathBuf> {
    std::env::args_os()
        .skip(1)
        .find(|a| !a.to_string_lossy().starts_with("-psn_"))
        .map(PathBuf::from)
}

/// Lets the OS deliver main-thread work (AVFoundation status updates) while nothing
/// else runs the event loop: used by the headless self-test.
pub fn pump_os_events(wait: std::time::Duration) {
    #[cfg(target_os = "macos")]
    mac::run_loop_for(wait);
    #[cfg(not(target_os = "macos"))]
    std::thread::sleep(wait);
}

/// Opens the Sound settings, where the Mac's audio output is chosen (speakers,
/// headphones, Bluetooth, HDMI to a projector).
pub fn open_sound_settings() {
    #[cfg(target_os = "macos")]
    {
        let url = "x-apple.systempreferences:com.apple.preference.sound";
        if let Err(e) = std::process::Command::new("/usr/bin/open").arg(url).spawn() {
            log::warn!("không mở được cài đặt Âm thanh: {e}");
        }
    }
}

/// Label prefix for keyboard shortcuts in the UI.
pub const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};

/// Native menu bar handle. Must be created after the event loop (inside the app).
pub struct NativeMenu {
    #[cfg(target_os = "macos")]
    inner: mac::MacMenu,
}

impl NativeMenu {
    pub fn new(ctx: &egui::Context) -> Self {
        let _ = REPAINT.set(ctx.clone());
        Self {
            #[cfg(target_os = "macos")]
            inner: mac::MacMenu::new(),
        }
    }

    pub fn poll(&mut self) -> Vec<MenuAction> {
        #[cfg(target_os = "macos")]
        return self.inner.poll();
        #[cfg(not(target_os = "macos"))]
        Vec::new()
    }

    /// Keeps menu labels in step with the app state.
    pub fn sync(&mut self, presenting: bool, remote_on: bool, stage_on: bool) {
        #[cfg(target_os = "macos")]
        self.inner.sync(presenting, remote_on, stage_on);
        #[cfg(not(target_os = "macos"))]
        let _ = (presenting, remote_on, stage_on);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::{Receiver, channel};

    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{
        AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
    };
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, NSObject, Sel};
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{NSApplication, NSApplicationWillFinishLaunchingNotification};
    use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSUInteger, NSURL};

    use super::{HAS_UNSAVED_CHANGES, MenuAction, QUIT_REQUESTED, push_opened_file, wake_ui};

    /// Runs the current thread's run loop (and with it the main dispatch queue).
    pub fn run_loop_for(wait: std::time::Duration) {
        use objc2_foundation::{NSDate, NSRunLoop};
        let until = NSDate::dateWithTimeIntervalSinceNow(wait.as_secs_f64());
        NSRunLoop::currentRunLoop().runUntilDate(&until);
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and this class
        // implements no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "DTShowLaunchObserver"]
        struct LaunchObserver;

        impl LaunchObserver {
            #[unsafe(method(dtshowWillFinishLaunching:))]
            fn will_finish_launching(&self, _notification: &NSNotification) {
                extend_app_delegate(self.mtm());
            }
        }
    );

    impl LaunchObserver {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    /// winit owns the application delegate (and panics if it is replaced), so
    /// the two callbacks we need are added to winit's delegate class instead.
    /// This runs at will-finish-launching: after winit installed its delegate
    /// and before AppKit delivers "open document" events.
    fn extend_app_delegate(mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&app, delegate] };
        let Some(delegate) = delegate else {
            log::warn!("no application delegate; Finder open and quit prompts disabled");
            return;
        };
        let class = delegate.class() as *const AnyClass as *mut AnyClass;

        type OpenUrls =
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut NSArray<NSURL>);
        type ShouldTerminate =
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> NSUInteger;
        // SAFETY: the type encodings match the function signatures
        // (void, self, _cmd, id, id) and (NSUInteger, self, _cmd, id); the
        // class is a live, registered Objective-C class.
        unsafe {
            let open: Imp = std::mem::transmute::<OpenUrls, Imp>(application_open_urls);
            if !objc2::ffi::class_addMethod(
                class,
                sel!(application:openURLs:),
                open,
                c"v@:@@".as_ptr(),
            )
            .as_bool()
            {
                log::warn!("application:openURLs: already defined; Finder open not hooked");
            }
            let quit: Imp =
                std::mem::transmute::<ShouldTerminate, Imp>(application_should_terminate);
            if !objc2::ffi::class_addMethod(
                class,
                sel!(applicationShouldTerminate:),
                quit,
                c"Q@:@".as_ptr(),
            )
            .as_bool()
            {
                log::warn!("applicationShouldTerminate: already defined; quit prompt not hooked");
            }
        }
    }

    unsafe extern "C-unwind" fn application_open_urls(
        _this: *mut AnyObject,
        _cmd: Sel,
        _application: *mut AnyObject,
        urls: *mut NSArray<NSURL>,
    ) {
        // SAFETY: AppKit passes a valid NSArray<NSURL> for the call's duration.
        let Some(urls) = (unsafe { urls.as_ref() }) else {
            return;
        };
        for url in urls.iter() {
            if let Some(path) = url.path() {
                push_opened_file(path.to_string().into());
            }
        }
    }

    /// Dock "Quit", Cmd+Q and logout all end up here. With unsaved changes the
    /// app asks first instead of quitting on the spot.
    unsafe extern "C-unwind" fn application_should_terminate(
        _this: *mut AnyObject,
        _cmd: Sel,
        _sender: *mut AnyObject,
    ) -> NSUInteger {
        const TERMINATE_CANCEL: NSUInteger = 0;
        const TERMINATE_NOW: NSUInteger = 1;
        if HAS_UNSAVED_CHANGES.load(Ordering::SeqCst) {
            QUIT_REQUESTED.store(true, Ordering::SeqCst);
            wake_ui();
            TERMINATE_CANCEL
        } else {
            TERMINATE_NOW
        }
    }

    pub fn install_app_delegate() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let observer = LaunchObserver::new(mtm);
        // SAFETY: the selector exists on `LaunchObserver` and takes one
        // NSNotification argument; the observer is leaked below, so it outlives
        // the notification center's unretained reference.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &observer,
                sel!(dtshowWillFinishLaunching:),
                Some(NSApplicationWillFinishLaunchingNotification),
                None,
            );
        }
        std::mem::forget(observer);
    }

    const ID_NEW: &str = "file.new";
    const ID_OPEN: &str = "file.open";
    const ID_SAVE: &str = "file.save";
    const ID_SAVE_AS: &str = "file.save_as";
    const ID_START: &str = "show.start";
    const ID_BLACK: &str = "show.black";
    const ID_NEXT: &str = "show.next";
    const ID_PREV: &str = "show.prev";
    const ID_REMOTE: &str = "show.remote";
    const ID_STAGE: &str = "show.stage";
    const ID_LICENSES: &str = "app.licenses";

    /// Opens the license notices bundled in `Contents/Resources` (see build-app.sh).
    fn open_licenses() {
        let file = std::env::current_exe().ok().and_then(|exe| {
            let f = exe
                .parent()?
                .parent()?
                .join("Resources/THIRD-PARTY-LICENSES.html");
            f.is_file().then_some(f)
        });
        match file {
            Some(f) => {
                if let Err(e) = std::process::Command::new("/usr/bin/open").arg(f).spawn() {
                    log::warn!("could not open the license notices: {e}");
                }
            }
            None => log::warn!("THIRD-PARTY-LICENSES.html is not in the app bundle"),
        }
    }

    pub struct MacMenu {
        _menu: Menu,
        start: MenuItem,
        remote: CheckMenuItem,
        stage: CheckMenuItem,
        rx: Receiver<MenuAction>,
        last: Option<(bool, bool, bool)>,
    }

    fn cmd(code: Code) -> Option<Accelerator> {
        Some(Accelerator::new(Modifiers::META, code))
    }

    impl MacMenu {
        pub fn new() -> Self {
            let menu = Menu::new();

            let about = PredefinedMenuItem::about(
                Some("Giới thiệu DT Show"),
                Some(AboutMetadata {
                    name: Some("DT Show".into()),
                    version: Some(env!("CARGO_PKG_VERSION").into()),
                    comments: Some(
                        "Trình chiếu sự kiện: khán giả chỉ thấy đúng thứ bạn chọn.".into(),
                    ),
                    copyright: Some("© 2026 DT Office · Giấy phép MIT".into()),
                    website: Some("https://github.com/dtoffice1921/dt-show".into()),
                    ..Default::default()
                }),
            );
            let app_menu = Submenu::with_items(
                "DT Show",
                true,
                &[
                    &about,
                    &MenuItem::with_id(ID_LICENSES, "Giấy phép mã nguồn mở…", true, None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::services(Some("Dịch vụ")),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::hide(Some("Ẩn DT Show")),
                    &PredefinedMenuItem::hide_others(Some("Ẩn ứng dụng khác")),
                    &PredefinedMenuItem::show_all(Some("Hiện tất cả")),
                    &PredefinedMenuItem::separator(),
                    // Goes through applicationShouldTerminate, which checks for unsaved work.
                    &PredefinedMenuItem::quit(Some("Thoát DT Show")),
                ],
            )
            .expect("app menu");

            let file_menu = Submenu::with_items(
                "Tệp",
                true,
                &[
                    &MenuItem::with_id(ID_NEW, "Chương trình mới", true, cmd(Code::KeyN)),
                    &MenuItem::with_id(ID_OPEN, "Mở…", true, cmd(Code::KeyO)),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::close_window(Some("Đóng cửa sổ")),
                    &MenuItem::with_id(ID_SAVE, "Lưu", true, cmd(Code::KeyS)),
                    &MenuItem::with_id(
                        ID_SAVE_AS,
                        "Lưu thành…",
                        true,
                        Some(Accelerator::new(
                            Modifiers::META | Modifiers::SHIFT,
                            Code::KeyS,
                        )),
                    ),
                ],
            )
            .expect("file menu");

            // Arrow keys, Space and B are deliberately not menu shortcuts: as key
            // equivalents they would be swallowed even while typing in a text field.
            let start = MenuItem::with_id(
                ID_START,
                "Bắt đầu chiếu",
                true,
                Some(Accelerator::new(
                    Modifiers::META | Modifiers::ALT,
                    Code::KeyP,
                )),
            );
            let remote =
                CheckMenuItem::with_id(ID_REMOTE, "Điều khiển từ điện thoại", true, false, None);
            let stage = CheckMenuItem::with_id(ID_STAGE, "Màn sân khấu", true, false, None);
            let show_menu = Submenu::with_items(
                "Trình chiếu",
                true,
                &[
                    &start,
                    &MenuItem::with_id(ID_BLACK, "Màn đen  (B)", true, None),
                    &PredefinedMenuItem::separator(),
                    &MenuItem::with_id(ID_NEXT, "Mục kế  (→)", true, None),
                    &MenuItem::with_id(ID_PREV, "Mục trước  (←)", true, None),
                    &PredefinedMenuItem::separator(),
                    &remote,
                    &stage,
                ],
            )
            .expect("show menu");

            let window_menu = Submenu::with_items(
                "Cửa sổ",
                true,
                &[
                    &PredefinedMenuItem::minimize(Some("Thu nhỏ")),
                    &PredefinedMenuItem::maximize(Some("Phóng to")),
                    &PredefinedMenuItem::fullscreen(Some("Toàn màn hình")),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::bring_all_to_front(Some("Đưa tất cả lên trước")),
                ],
            )
            .expect("window menu");

            menu.append_items(&[&app_menu, &file_menu, &show_menu, &window_menu])
                .expect("menu bar");
            menu.init_for_nsapp();
            window_menu.set_as_windows_menu_for_nsapp();

            let (tx, rx) = channel();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                let action = match event.id().as_ref() {
                    ID_NEW => MenuAction::New,
                    ID_OPEN => MenuAction::Open,
                    ID_SAVE => MenuAction::Save,
                    ID_SAVE_AS => MenuAction::SaveAs,
                    ID_START => MenuAction::StartStop,
                    ID_BLACK => MenuAction::Black,
                    ID_NEXT => MenuAction::Next,
                    ID_PREV => MenuAction::Prev,
                    ID_REMOTE => MenuAction::Remote,
                    ID_STAGE => MenuAction::Stage,
                    ID_LICENSES => return open_licenses(),
                    _ => return,
                };
                let _ = tx.send(action);
                wake_ui();
            })));

            Self {
                _menu: menu,
                start,
                remote,
                stage,
                rx,
                last: None,
            }
        }

        pub fn poll(&mut self) -> Vec<MenuAction> {
            self.rx.try_iter().collect()
        }

        pub fn sync(&mut self, presenting: bool, remote_on: bool, stage_on: bool) {
            let state = (presenting, remote_on, stage_on);
            if self.last == Some(state) {
                return;
            }
            self.last = Some(state);
            self.start.set_text(if presenting {
                "Dừng chiếu"
            } else {
                "Bắt đầu chiếu"
            });
            self.remote.set_checked(remote_on);
            self.stage.set_checked(stage_on);
        }
    }
}
