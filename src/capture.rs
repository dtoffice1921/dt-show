//! Live pictures of windows open on this Mac ("Cửa sổ đang mở" items): a browser,
//! a spreadsheet, a video call… shown on the audience screen while the operator
//! keeps using them.
//!
//! The list of windows comes from `CGWindowListCopyWindowInfo` and each frame from
//! `CGWindowListCreateImage`, which captures the window's own pixels even when
//! another window (DT Show's audience window included) covers it. macOS asks for
//! the Screen Recording permission the first time; without it the list has no
//! window titles and the pictures stay empty, which the operator is told
//! (`access`). A minimized window has no picture.
//!
//! Capturing runs on its own thread, at a high rate for windows on the audience
//! screen and a low one for previews. The renderer asks for the windows it paints
//! each frame (`Capturer::texture`); a window nobody painted for a few seconds is
//! no longer captured.
//!
//! On Linux (development builds) `DT_SHOW_FAKE_MEDIA=1` lists three pretend windows
//! with moving pictures, so the UI can be built and screenshotted there.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{ColorImage, TextureHandle, TextureOptions};
use serde::{Deserialize, Serialize};

/// A window an item shows, as saved in the `.dtshow` file. Window numbers change
/// when an app restarts, so the app name and title find it again (`resolve`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct WindowRef {
    /// The app that owns the window ("Google Chrome").
    pub app: String,
    /// Its title when it was picked (may be empty without Screen Recording access).
    #[serde(default)]
    pub title: String,
    /// The window number when it was picked: tried first.
    #[serde(default)]
    pub id: u32,
}

impl WindowRef {
    pub fn label(&self) -> String {
        if self.title.is_empty() {
            self.app.clone()
        } else {
            format!("{} — {}", self.app, self.title)
        }
    }
}

/// A window open now.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub id: u32,
    pub app: String,
    pub title: String,
    /// In points.
    pub size: [f32; 2],
}

impl WindowInfo {
    pub fn to_ref(&self) -> WindowRef {
        WindowRef {
            app: self.app.clone(),
            title: self.title.clone(),
            id: self.id,
        }
    }
}

/// The open window `r` means now: the same number if that window is still the
/// app's, else the app's window with the same title, else the app's only (or
/// first) window.
pub fn resolve(r: &WindowRef, open: &[WindowInfo]) -> Option<u32> {
    let of_app: Vec<&WindowInfo> = open.iter().filter(|w| w.app == r.app).collect();
    of_app
        .iter()
        .find(|w| w.id == r.id)
        .or_else(|| {
            of_app
                .iter()
                .find(|w| !r.title.is_empty() && w.title == r.title)
        })
        .or_else(|| of_app.first())
        .map(|w| w.id)
}

/// Whether DT Show may capture other apps' windows (Screen Recording).
pub fn access() -> bool {
    backend::access()
}

/// Asks macOS for Screen Recording access: the first time it shows its dialog;
/// after a refusal it only opens the setting.
pub fn request_access() {
    backend::request_access();
}

/// Windows of other apps on screen now, front to back, without tiny ones (menu
/// bar extras, tooltips).
pub fn windows() -> Vec<WindowInfo> {
    backend::windows()
        .into_iter()
        .filter(|w| w.size[0] >= 120.0 && w.size[1] >= 80.0)
        .collect()
}

/// Columns and rows for `n` windows side by side on a 16:9 screen.
pub fn grid(n: usize) -> (usize, usize) {
    let cols = match n {
        0 | 1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        _ => 4,
    };
    (cols, n.max(1).div_ceil(cols))
}

/// How often a window is captured: on the audience screen, or for a preview.
const LIVE_EVERY: Duration = Duration::from_millis(66);
const PREVIEW_EVERY: Duration = Duration::from_millis(500);
/// A window nobody painted for this long is no longer captured.
const FORGET_AFTER: Duration = Duration::from_secs(3);
/// The window list is read again this often to follow windows that came back.
const LIST_EVERY: Duration = Duration::from_secs(1);
/// Longest side of a captured picture.
const MAX_SIDE: u32 = 2560;

struct Want {
    live: bool,
    seen: Instant,
}

/// What the capture thread hands back.
enum Frame {
    Image(WindowRef, ColorImage),
    /// The window is not open (closed, minimized, or no access).
    Missing(WindowRef),
}

/// Captures the windows the renderer paints, on a worker thread.
pub struct Capturer {
    wants: Arc<Mutex<HashMap<WindowRef, Want>>>,
    rx: Receiver<Frame>,
    textures: HashMap<WindowRef, TextureHandle>,
    missing: HashMap<WindowRef, Instant>,
    /// Screen Recording access, as the capture thread last found it.
    access: Arc<AtomicBool>,
}

impl Capturer {
    pub fn new(ctx: &egui::Context) -> Self {
        let wants: Arc<Mutex<HashMap<WindowRef, Want>>> = Arc::default();
        let (tx, rx) = channel();
        let shared = wants.clone();
        let repaint = ctx.clone();
        let access = Arc::new(AtomicBool::new(backend::access()));
        let found = access.clone();
        std::thread::Builder::new()
            .name("window-capture".into())
            .spawn(move || capture_loop(shared, tx, repaint, found))
            .expect("không tạo được luồng chụp cửa sổ");
        Self {
            wants,
            rx,
            textures: HashMap::new(),
            missing: HashMap::new(),
            access,
        }
    }

    /// Uploads the pictures captured since the last frame. Call once per frame.
    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(frame) = self.rx.try_recv() {
            match frame {
                Frame::Image(r, image) => {
                    self.missing.remove(&r);
                    match self.textures.get_mut(&r) {
                        Some(t) => t.set(image, TextureOptions::LINEAR),
                        None => {
                            let t = ctx.load_texture(
                                format!("window-{}", r.label()),
                                image,
                                TextureOptions::LINEAR,
                            );
                            self.textures.insert(r, t);
                        }
                    }
                }
                Frame::Missing(r) => {
                    self.missing.insert(r, Instant::now());
                }
            }
        }
        // Textures of windows nobody shows any more.
        if let Ok(wants) = self.wants.lock() {
            self.textures.retain(|r, _| wants.contains_key(r));
        }
    }

    /// The latest picture of `r`, and from now on keeps capturing it: often when
    /// `live` (on the audience screen), else a couple of times a second.
    pub fn texture(&mut self, r: &WindowRef, live: bool) -> Option<&TextureHandle> {
        if let Ok(mut wants) = self.wants.lock() {
            let want = wants.entry(r.clone()).or_insert(Want {
                live,
                seen: Instant::now(),
            });
            want.seen = Instant::now();
            want.live |= live;
        }
        self.textures.get(r)
    }

    /// Whether the last capture of `r` found no window.
    pub fn is_missing(&self, r: &WindowRef) -> bool {
        self.missing.contains_key(r) && !self.textures.contains_key(r)
    }

    /// Whether DT Show may capture windows (Screen Recording), checked while
    /// windows are being captured.
    pub fn has_access(&self) -> bool {
        self.access.load(Ordering::Relaxed)
    }
}

fn capture_loop(
    wants: Arc<Mutex<HashMap<WindowRef, Want>>>,
    tx: Sender<Frame>,
    repaint: egui::Context,
    access: Arc<AtomicBool>,
) {
    let mut open: Vec<WindowInfo> = Vec::new();
    let mut listed: Option<Instant> = None;
    let mut last: HashMap<WindowRef, Instant> = HashMap::new();
    loop {
        let todo: Vec<(WindowRef, bool)> = match wants.lock() {
            Ok(mut w) => {
                w.retain(|_, want| want.seen.elapsed() < FORGET_AFTER);
                // `live` lasts only while the audience screen keeps painting it
                for want in w.values_mut() {
                    if want.seen.elapsed() > Duration::from_millis(400) {
                        want.live = false;
                    }
                }
                w.iter().map(|(r, want)| (r.clone(), want.live)).collect()
            }
            Err(_) => return,
        };
        last.retain(|r, _| todo.iter().any(|(t, _)| t == r));
        if todo.is_empty() {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        if listed.is_none_or(|at| at.elapsed() > LIST_EVERY) {
            open = backend::windows();
            listed = Some(Instant::now());
            access.store(backend::access(), Ordering::Relaxed);
        }
        let mut sent = false;
        for (r, live) in todo {
            let every = if live { LIVE_EVERY } else { PREVIEW_EVERY };
            if last.get(&r).is_some_and(|at| at.elapsed() < every) {
                continue;
            }
            last.insert(r.clone(), Instant::now());
            let frame = match resolve(&r, &open).and_then(|id| backend::grab(id, MAX_SIDE)) {
                Some(image) => Frame::Image(r, image),
                None => Frame::Missing(r),
            };
            if tx.send(frame).is_err() {
                return;
            }
            sent = true;
        }
        if sent {
            repaint.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use super::WindowInfo;
    use egui::ColorImage;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2_core_foundation::{CFArray, CFString};
    use objc2_core_graphics::{
        CGPreflightScreenCaptureAccess, CGRectNull, CGRequestScreenCaptureAccess,
        CGWindowImageOption, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds,
        kCGWindowLayer, kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

    pub fn access() -> bool {
        CGPreflightScreenCaptureAccess()
    }

    pub fn request_access() {
        CGRequestScreenCaptureAccess();
    }

    fn ns(key: &CFString) -> &NSString {
        // SAFETY: CFStringRef and NSString * are the same object (toll-free bridging).
        unsafe { &*(key as *const CFString).cast::<NSString>() }
    }

    pub fn windows() -> Vec<WindowInfo> {
        autoreleasepool(|_| {
            let options =
                CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
            let Some(list) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
                return Vec::new();
            };
            // SAFETY: a CFArray of CFDictionary is an NSArray of NSDictionary
            // (toll-free bridging); the array lives until the end of this closure.
            let list: &NSArray<NSDictionary<NSString, AnyObject>> =
                unsafe { &*(&*list as *const CFArray).cast() };
            let me = std::process::id() as i64;
            let mut out = Vec::new();
            for d in list.iter() {
                let get = |k: &CFString| d.objectForKey(ns(k));
                let num = |k: &CFString| {
                    get(k).and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.as_f64()))
                };
                let text = |k: &CFString| {
                    get(k)
                        .and_then(|v| v.downcast_ref::<NSString>().map(|s| s.to_string()))
                        .unwrap_or_default()
                };
                // Ordinary windows only (menus, the Dock and overlays sit on other
                // layers), never DT Show's own.
                if num(unsafe { kCGWindowLayer }) != Some(0.0)
                    || num(unsafe { kCGWindowOwnerPID }).map(|p| p as i64) == Some(me)
                    || num(unsafe { kCGWindowAlpha }).is_some_and(|a| a <= 0.0)
                {
                    continue;
                }
                let Some(id) = num(unsafe { kCGWindowNumber }) else {
                    continue;
                };
                let size = get(unsafe { kCGWindowBounds })
                    .and_then(|b| {
                        let b = b.downcast_ref::<NSDictionary>()?;
                        let f = |k: &str| {
                            b.objectForKey(&NSString::from_str(k))
                                .and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.as_f64()))
                        };
                        Some([f("Width")? as f32, f("Height")? as f32])
                    })
                    .unwrap_or([0.0, 0.0]);
                out.push(WindowInfo {
                    id: id as u32,
                    app: text(unsafe { kCGWindowOwnerName }),
                    title: text(unsafe { kCGWindowName }),
                    size,
                });
            }
            out
        })
    }

    #[allow(deprecated)] // ScreenCaptureKit needs macOS 12.3+; this works on 11 to 26
    pub fn grab(id: u32, max_side: u32) -> Option<ColorImage> {
        use objc2_core_graphics::CGWindowListCreateImage;
        autoreleasepool(|_| {
            let image = CGWindowListCreateImage(
                unsafe { CGRectNull },
                CGWindowListOption::OptionIncludingWindow,
                id,
                CGWindowImageOption::BoundsIgnoreFraming | CGWindowImageOption::NominalResolution,
            )?;
            let w = objc2_core_graphics::CGImage::width(Some(&image));
            let h = objc2_core_graphics::CGImage::height(Some(&image));
            // no access: macOS hands back a picture of nothing
            if w <= 1 || h <= 1 {
                return None;
            }
            crate::codec::scaled_cgimage(&image, max_side).ok()
        })
    }

    use objc2_core_graphics::CGWindowListCopyWindowInfo;
}

#[cfg(not(target_os = "macos"))]
mod backend {
    use super::WindowInfo;
    use egui::{Color32, ColorImage};

    fn fake() -> bool {
        std::env::var_os("DT_SHOW_FAKE_MEDIA").is_some()
    }

    pub fn access() -> bool {
        fake()
    }

    pub fn request_access() {}

    pub fn windows() -> Vec<WindowInfo> {
        if !fake() {
            return Vec::new();
        }
        let w = |id: u32, app: &str, title: &str, size: [f32; 2]| WindowInfo {
            id,
            app: app.into(),
            title: title.into(),
            size,
        };
        vec![
            w(
                101,
                "Trình duyệt",
                "Bảng tương tác lớp 10A3",
                [1440.0, 900.0],
            ),
            w(102, "Bảng tính", "Danh sách khách mời", [1200.0, 800.0]),
            w(103, "Ghi chú", "Kịch bản chương trình", [800.0, 1000.0]),
        ]
    }

    /// A pretend window: a title bar, colored cards and a bar that moves.
    pub fn grab(id: u32, _max_side: u32) -> Option<ColorImage> {
        let info = windows().into_iter().find(|w| w.id == id)?;
        let (w, h) = ((info.size[0] / 2.0) as usize, (info.size[1] / 2.0) as usize);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f32())
            .unwrap_or(0.0);
        let colors = [
            Color32::from_rgb(76, 163, 90),
            Color32::from_rgb(124, 58, 237),
            Color32::from_rgb(53, 102, 224),
            Color32::from_rgb(42, 150, 130),
        ];
        let mut pixels = vec![Color32::from_rgb(240, 242, 250); w * h];
        let bar = ((t * 0.25 + id as f32 * 0.3).fract() * w as f32) as usize;
        for y in 0..h {
            for x in 0..w {
                let px = &mut pixels[y * w + x];
                if y < 28 {
                    *px = Color32::WHITE;
                } else if y < 32 {
                    *px = colors[id as usize % 4];
                } else {
                    let col = x * 4 / w.max(1);
                    let card_top = 50 + (col * 13) % 40;
                    if x % (w / 4).max(1) > 8 && y > card_top && y < card_top + h / 3 {
                        *px = colors[col % 4];
                    }
                }
                if x.abs_diff(bar) < 3 && y >= 32 {
                    *px = Color32::from_rgb(229, 72, 62);
                }
            }
        }
        Some(ColorImage::new([w, h], pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: u32, app: &str, title: &str) -> WindowInfo {
        WindowInfo {
            id,
            app: app.into(),
            title: title.into(),
            size: [800.0, 600.0],
        }
    }

    #[test]
    fn a_saved_window_is_found_again_after_the_app_restarts() {
        let open = [
            info(7, "Safari", "Bảng lớp 10A3"),
            info(9, "Safari", "Tin tức"),
            info(12, "Numbers", "Khách mời"),
        ];
        let r = |app: &str, title: &str, id| WindowRef {
            app: app.into(),
            title: title.into(),
            id,
        };
        assert_eq!(
            resolve(&r("Safari", "Tin tức", 9), &open),
            Some(9),
            "cùng số cửa sổ"
        );
        assert_eq!(
            resolve(&r("Safari", "Tin tức", 40), &open),
            Some(9),
            "theo tên cửa sổ"
        );
        assert_eq!(
            resolve(&r("Numbers", "Bảng cũ", 3), &open),
            Some(12),
            "cửa sổ duy nhất của app"
        );
        assert_eq!(
            resolve(&r("Safari", "", 1), &open),
            Some(7),
            "cửa sổ trước nhất"
        );
        assert_eq!(
            resolve(&r("Keynote", "", 7), &open),
            None,
            "số cửa sổ của app khác không tính"
        );
    }

    #[test]
    fn windows_share_the_screen_in_a_grid() {
        assert_eq!(grid(1), (1, 1));
        assert_eq!(grid(2), (2, 1));
        assert_eq!(grid(3), (2, 2));
        assert_eq!(grid(4), (2, 2));
        assert_eq!(grid(5), (3, 2));
        assert_eq!(grid(9), (3, 3));
        assert_eq!(grid(10), (4, 3));
    }

    #[test]
    fn a_window_ref_reads_as_app_and_title() {
        let r = WindowRef {
            app: "Safari".into(),
            title: String::new(),
            id: 1,
        };
        assert_eq!(r.label(), "Safari");
        let t = WindowRef {
            title: "Bảng".into(),
            ..r
        };
        assert_eq!(t.label(), "Safari — Bảng");
    }
}
