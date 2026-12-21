//! Data model of a show (the `.dtshow` file).
//!
//! Everything here is plain data serialized as JSON. Runtime state (live item,
//! drawings, timers…) lives in `live.rs` and is never saved.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const FILE_EXTENSION: &str = "dtshow";
pub const FORMAT_VERSION: u32 = 1;

/// A show: playlist items plus overlays.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Show {
    pub version: u32,
    pub title: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub overlays: Overlays,
}

impl Default for Show {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            title: "Chương trình mới".into(),
            items: Vec::new(),
            overlays: Overlays::default(),
        }
    }
}

/// One playlist entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    pub id: Uuid,
    pub title: String,
    pub kind: ItemKind,
    /// Private notes, shown only to the operator and on the stage display.
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub transition: Transition,
    /// Music that starts when this item goes live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music: Option<ItemMusic>,
}

/// A track attached to an item ("Nhạc kèm"): it starts in the background-music slot
/// when the item goes live.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemMusic {
    pub path: PathBuf,
    /// 0.0 – 1.0.
    #[serde(default = "full_volume")]
    pub volume: f32,
    #[serde(default = "yes")]
    pub looping: bool,
    /// Keeps playing under the following items; otherwise it fades out when the show
    /// moves on.
    #[serde(default = "yes")]
    pub keep_playing: bool,
}

impl ItemMusic {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            volume: 1.0,
            looping: true,
            keep_playing: true,
        }
    }
}

fn yes() -> bool {
    true
}

impl Item {
    pub fn new(title: impl Into<String>, kind: ItemKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            kind,
            notes: String::new(),
            transition: Transition::default(),
            music: None,
        }
    }

    /// Volume, looping and path of the music this item starts, if any: a background
    /// music item, or music attached to another item.
    pub fn music_track(&self) -> Option<(&Path, f32, bool)> {
        match &self.kind {
            ItemKind::Audio {
                path,
                volume,
                looping,
                background: true,
                ..
            } => Some((path, *volume, *looping)),
            ItemKind::Audio { .. } | ItemKind::Video { .. } => None,
            _ => self
                .music
                .as_ref()
                .map(|m| (m.path.as_path(), m.volume, m.looping)),
        }
    }

    /// Builds the matching item for a path (files or folders dropped on the window).
    pub fn from_path(path: &Path) -> Option<Self> {
        let title = path
            .file_stem()
            .or_else(|| path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        // Keynote, Pages and Numbers files can be folders (packages).
        if ext == "pdf" || document_kind(&ext).is_some() {
            return Some(Self::new(title, ItemKind::pdf(path.to_path_buf())));
        }
        if path.is_dir() {
            return Some(Self::new(
                title,
                ItemKind::ImageFolder {
                    path: path.to_path_buf(),
                    interval_secs: 5.0,
                    fit: Fit::Contain,
                },
            ));
        }
        if is_image_extension(&ext) {
            return Some(Self::new(
                title,
                ItemKind::Image {
                    path: path.to_path_buf(),
                    fit: Fit::Contain,
                    auto_advance_secs: None,
                },
            ));
        }
        if is_video_extension(&ext) {
            return Some(Self::new(title, ItemKind::video(path.to_path_buf())));
        }
        if is_audio_extension(&ext) {
            return Some(Self::new(title, ItemKind::audio(path.to_path_buf())));
        }
        None
    }

    /// Section items are only playlist headers; they never go on screen.
    pub fn is_presentable(&self) -> bool {
        !matches!(self.kind, ItemKind::Section { .. })
    }
}

/// Images ImageIO decodes on macOS (camera RAW included). Linux development builds
/// decode only PNG, JPEG, GIF, WebP and BMP.
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "avif", "tif", "tiff", "psd",
    "ico", "jp2", "dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2",
];
/// Containers AVFoundation plays.
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "3gp"];
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "wav", "aif", "aiff", "aifc", "caf", "flac",
];
/// Presentations, text documents and spreadsheets: converted to PDF (`convert.rs`).
pub const SLIDES_EXTENSIONS: &[&str] =
    &["pptx", "ppt", "pps", "ppsx", "pptm", "potx", "key", "odp"];
pub const TEXT_DOC_EXTENSIONS: &[&str] = &[
    "docx", "doc", "docm", "dotx", "rtf", "rtfd", "odt", "pages", "txt", "md", "html", "htm",
];
pub const SHEET_EXTENSIONS: &[&str] = &["xlsx", "xls", "xlsm", "csv", "numbers", "ods"];
/// Formats AVFoundation cannot open, with the advice shown when one is dropped.
pub const UNSUPPORTED_MEDIA: &[&str] = &[
    "mkv", "avi", "webm", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "vob", "ogg", "ogv",
    "opus", "wma",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Slides,
    Text,
    Sheet,
}

pub fn document_kind(ext: &str) -> Option<DocKind> {
    if SLIDES_EXTENSIONS.contains(&ext) {
        Some(DocKind::Slides)
    } else if TEXT_DOC_EXTENSIONS.contains(&ext) {
        Some(DocKind::Text)
    } else if SHEET_EXTENSIONS.contains(&ext) {
        Some(DocKind::Sheet)
    } else {
        None
    }
}

pub fn is_image_extension(ext: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&ext)
}

pub fn is_video_extension(ext: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext)
}

pub fn is_audio_extension(ext: &str) -> bool {
    AUDIO_EXTENSIONS.contains(&ext)
}

/// Lower-case extension of a path ("" when it has none).
pub fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Filters for the add-files dialog: (label, extensions). The first one has them all.
pub fn file_dialog_filters() -> Vec<(&'static str, Vec<&'static str>)> {
    let docs: Vec<&str> = std::iter::once("pdf")
        .chain(SLIDES_EXTENSIONS.iter().copied())
        .chain(TEXT_DOC_EXTENSIONS.iter().copied())
        .chain(SHEET_EXTENSIONS.iter().copied())
        .collect();
    let groups = [
        ("PDF, PowerPoint, Keynote, Word, Excel…", docs),
        ("Ảnh", IMAGE_EXTENSIONS.to_vec()),
        ("Video", VIDEO_EXTENSIONS.to_vec()),
        ("Nhạc", AUDIO_EXTENSIONS.to_vec()),
    ];
    let all = groups.iter().flat_map(|(_, e)| e.iter().copied()).collect();
    std::iter::once(("Tất cả tệp DT Show mở được", all))
        .chain(groups)
        .collect()
}

fn full_volume() -> f32 {
    1.0
}

/// Lists the images in a folder, sorted by name.
pub fn list_folder_images(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|e| is_image_extension(&e.to_string_lossy().to_ascii_lowercase()))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Fit {
    /// Fit inside the frame, keep aspect ratio, letterbox.
    #[default]
    Contain,
    /// Fill the frame, cropping the overflow.
    Cover,
}

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemKind {
    /// Colored group header in the playlist.
    Section {
        color: Rgb,
    },
    Image {
        path: PathBuf,
        fit: Fit,
        auto_advance_secs: Option<f32>,
    },
    /// Automatic slideshow of a folder of images.
    ImageFolder {
        path: PathBuf,
        interval_secs: f32,
        fit: Fit,
    },
    /// A PDF, or a document converted to PDF (PowerPoint, Keynote, Word, Excel…).
    /// Each page, or each part of a page (`view`), is a step: Next flips through
    /// them, then moves to the next item.
    Pdf {
        path: PathBuf,
        #[serde(default)]
        view: PageView,
        /// Extra clockwise rotation in degrees: 0, 90, 180 or 270.
        #[serde(default)]
        rotation: u16,
        /// A slide deck plays in PowerPoint or Keynote, with its animations and
        /// videos, when the Mac has one (`slideshow.rs`); the PDF is then only for
        /// previews. Ignored for other documents.
        #[serde(default = "yes")]
        play_in_app: bool,
        /// Which app plays the deck. `Auto` follows the Mac's default app for the
        /// file (Finder › Get Info › Open with).
        #[serde(default)]
        player: DeckPlayer,
    },
    Text {
        text: String,
        size: f32,
        color: Rgb,
        background: Rgb,
    },
    /// "Starting in 05:00".
    Countdown {
        label: String,
        seconds: u32,
        auto_advance: bool,
        background: Rgb,
    },
    Clock {
        background: Rgb,
    },
    /// Blank board to draw on live.
    Whiteboard {
        background: Rgb,
    },
    /// Solid color screen (usually black) for holds and breaks.
    Blank {
        color: Rgb,
    },
    /// Video file; plays from the start each time it goes live.
    Video {
        path: PathBuf,
        fit: Fit,
        /// 0.0 – 1.0.
        #[serde(default = "full_volume")]
        volume: f32,
        #[serde(default)]
        looping: bool,
        /// Goes to the next item when the video ends.
        #[serde(default)]
        auto_advance: bool,
    },
    /// Live picture of one or more windows open on this Mac (a browser, a
    /// spreadsheet, a video call), side by side (`capture.rs`).
    Windows {
        windows: Vec<crate::capture::WindowRef>,
        #[serde(default)]
        fit: Fit,
        #[serde(default)]
        background: Rgb,
    },
    /// Music or a sound effect.
    Audio {
        path: PathBuf,
        #[serde(default = "full_volume")]
        volume: f32,
        #[serde(default)]
        looping: bool,
        #[serde(default)]
        auto_advance: bool,
        /// Background music: keeps playing under the following items until it is
        /// stopped or another background track starts.
        #[serde(default)]
        background: bool,
        /// What the audience sees while this item itself is live.
        #[serde(default)]
        screen: Rgb,
    },
}

impl ItemKind {
    pub fn label(&self) -> &'static str {
        match self {
            ItemKind::Section { .. } => "Phần",
            ItemKind::Image { .. } => "Ảnh",
            ItemKind::ImageFolder { .. } => "Thư mục ảnh",
            ItemKind::Pdf { path, .. } => match document_kind(&extension_of(path)) {
                None => "PDF",
                Some(DocKind::Slides) => "Trình chiếu",
                Some(DocKind::Text) => "Văn bản",
                Some(DocKind::Sheet) => "Bảng tính",
            },
            ItemKind::Text { .. } => "Chữ",
            ItemKind::Countdown { .. } => "Đếm ngược",
            ItemKind::Clock { .. } => "Đồng hồ",
            ItemKind::Whiteboard { .. } => "Bảng trắng",
            ItemKind::Blank { .. } => "Màn trống",
            ItemKind::Windows { .. } => "Cửa sổ đang mở",
            ItemKind::Video { .. } => "Video",
            ItemKind::Audio { .. } => "Nhạc",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            ItemKind::Section { .. } => "§",
            ItemKind::Image { .. } => "🖼",
            ItemKind::ImageFolder { .. } => "🗀",
            ItemKind::Pdf { .. } => "📄",
            ItemKind::Text { .. } => "T",
            ItemKind::Countdown { .. } => "⏳",
            ItemKind::Clock { .. } => "🕐",
            ItemKind::Whiteboard { .. } => "✏",
            ItemKind::Blank { .. } => "■",
            ItemKind::Windows { .. } => "⧉",
            ItemKind::Video { .. } => "🎬",
            ItemKind::Audio { .. } => "♪",
        }
    }

    /// A PDF or document item. Text documents (A4/Letter pages) start in "fit width"
    /// so the text is as large as the screen allows.
    pub fn pdf(path: PathBuf) -> Self {
        let view = match document_kind(&extension_of(&path)) {
            Some(DocKind::Text) => PageView::Width,
            _ => PageView::Page,
        };
        ItemKind::Pdf {
            path,
            view,
            rotation: 0,
            play_in_app: true,
            player: DeckPlayer::Auto,
        }
    }

    pub fn video(path: PathBuf) -> Self {
        ItemKind::Video {
            path,
            fit: Fit::Contain,
            volume: 1.0,
            looping: false,
            auto_advance: false,
        }
    }

    pub fn audio(path: PathBuf) -> Self {
        ItemKind::Audio {
            path,
            volume: 1.0,
            looping: false,
            auto_advance: false,
            background: true,
            screen: [0, 0, 0],
        }
    }

    /// The media file of items that reference one.
    pub fn path_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            ItemKind::Image { path, .. }
            | ItemKind::ImageFolder { path, .. }
            | ItemKind::Pdf { path, .. }
            | ItemKind::Video { path, .. }
            | ItemKind::Audio { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn default_text() -> Self {
        ItemKind::Text {
            text: "Chào mừng quý vị".into(),
            size: 96.0,
            color: [255, 255, 255],
            background: [16, 24, 40],
        }
    }

    pub fn default_countdown() -> Self {
        ItemKind::Countdown {
            label: "Chương trình bắt đầu sau".into(),
            seconds: 300,
            auto_advance: false,
            background: [10, 10, 14],
        }
    }
}

/// The app that plays a slide deck with its animations and videos.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeckPlayer {
    /// DT Office when installed (PowerPoint and OpenDocument decks), else the app
    /// macOS opens the file with, else PowerPoint, else Keynote.
    #[default]
    Auto,
    PowerPoint,
    Keynote,
    /// DT Office, the sister suite, driven through its control socket (`dtoffice.rs`).
    DtOffice,
}

impl DeckPlayer {
    pub const ALL: [DeckPlayer; 4] = [
        DeckPlayer::Auto,
        DeckPlayer::DtOffice,
        DeckPlayer::PowerPoint,
        DeckPlayer::Keynote,
    ];
    pub fn label(self) -> &'static str {
        match self {
            DeckPlayer::Auto => "Tự chọn (DT Office trước, rồi ứng dụng mặc định)",
            DeckPlayer::DtOffice => "DT Office",
            DeckPlayer::PowerPoint => "PowerPoint",
            DeckPlayer::Keynote => "Keynote",
        }
    }
}

/// How a PDF page fills the 16:9 screen.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum PageView {
    /// The whole page; a portrait page leaves wide black bars.
    #[default]
    Page,
    /// A portrait page in two steps, top half then bottom half.
    Halves,
    /// The page as wide as the screen; Next scrolls down a screen at a time.
    Width,
}

impl PageView {
    pub const ALL: [PageView; 3] = [PageView::Page, PageView::Halves, PageView::Width];
    pub fn label(self) -> &'static str {
        match self {
            PageView::Page => "Cả trang",
            PageView::Halves => "Nửa trang (2 bước mỗi trang)",
            PageView::Width => "Vừa chiều ngang (cuộn xuống)",
        }
    }
}

/// The band of a page shown in one step: full width, from `y0` to `y1` of the page
/// height (0 = top), measured on the page as displayed (after rotation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageCut {
    pub page: usize,
    pub y0: f32,
    pub y1: f32,
}

/// Page size as displayed after an extra clockwise rotation.
pub fn rotated_size(size: [f32; 2], rotation: u16) -> [f32; 2] {
    if (rotation / 90) % 2 == 1 {
        [size[1], size[0]]
    } else {
        size
    }
}

/// The steps of a PDF item. `sizes` are the page sizes in points (any unit), after the
/// PDF's own rotation.
pub fn page_cuts(sizes: &[[f32; 2]], view: PageView, rotation: u16) -> Vec<PageCut> {
    const FRAME_ASPECT: f32 = CANVAS_ASPECT;
    let mut cuts = Vec::new();
    for (page, size) in sizes.iter().enumerate() {
        let [w, h] = rotated_size(*size, rotation);
        let whole = PageCut {
            page,
            y0: 0.0,
            y1: 1.0,
        };
        if w <= 0.0 || h <= 0.0 {
            cuts.push(whole);
            continue;
        }
        match view {
            PageView::Page => cuts.push(whole),
            // Only portrait pages are split; a landscape half would be smaller.
            PageView::Halves if h > w * 1.05 => {
                cuts.push(PageCut {
                    page,
                    y0: 0.0,
                    y1: 0.5,
                });
                cuts.push(PageCut {
                    page,
                    y0: 0.5,
                    y1: 1.0,
                });
            }
            PageView::Halves => cuts.push(whole),
            PageView::Width => {
                // Height of a screen-shaped band at full page width, as a fraction of the page.
                let band = (w / FRAME_ASPECT) / h;
                if band >= 0.999 {
                    cuts.push(whole);
                    continue;
                }
                // Evenly spaced bands that overlap a little, first at the top, last at the bottom.
                let n = (1.0 / band).ceil() as usize;
                for i in 0..n {
                    let y0 = (1.0 - band) * i as f32 / (n - 1) as f32;
                    cuts.push(PageCut {
                        page,
                        y0,
                        y1: y0 + band,
                    });
                }
            }
        }
    }
    if cuts.is_empty() {
        cuts.push(PageCut {
            page: 0,
            y0: 0.0,
            y1: 1.0,
        });
    }
    cuts
}

/// Width / height of the audience frame (1920×1080).
pub const CANVAS_ASPECT: f32 = 16.0 / 9.0;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TransitionKind {
    #[default]
    Fade,
    Slide,
    Cut,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 3] = [
        TransitionKind::Fade,
        TransitionKind::Slide,
        TransitionKind::Cut,
    ];
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Fade => "Mờ dần",
            TransitionKind::Slide => "Trượt",
            TransitionKind::Cut => "Cắt ngay",
        }
    }
}

/// Effect used when this item *enters* the audience screen.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration_secs: f32,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Fade,
            duration_secs: 0.6,
        }
    }
}

/// Overlays sit above every item without interrupting it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Overlays {
    pub logo: LogoOverlay,
    pub lower_third: LowerThird,
    pub ticker: Ticker,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Corner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Corner::TopLeft => "Trên trái",
            Corner::TopRight => "Trên phải",
            Corner::BottomLeft => "Dưới trái",
            Corner::BottomRight => "Dưới phải",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct LogoOverlay {
    pub enabled: bool,
    pub path: Option<PathBuf>,
    pub corner: Corner,
}

/// Speaker name plate (lower third).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LowerThird {
    pub enabled: bool,
    pub name: String,
    pub role: String,
}

impl Default for LowerThird {
    fn default() -> Self {
        Self {
            enabled: false,
            name: "Nguyễn Văn A".into(),
            role: "Giám đốc điều hành".into(),
        }
    }
}

/// Scrolling announcement bar at the bottom.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ticker {
    pub enabled: bool,
    pub text: String,
}

impl Default for Ticker {
    fn default() -> Self {
        Self {
            enabled: false,
            text: "Xin quý vị vui lòng để điện thoại ở chế độ im lặng.".into(),
        }
    }
}

impl Show {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let data = std::fs::read(path)?;
        let mut show: Show = serde_json::from_slice(&data)?;
        if show.version > FORMAT_VERSION {
            anyhow::bail!(
                "Tệp được tạo bởi phiên bản mới hơn ({}), hãy cập nhật DT Show.",
                show.version
            );
        }
        show.resolve_relative_paths(path.parent().unwrap_or(Path::new(".")));
        Ok(show)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        // Media next to the show file is stored with relative paths so the whole
        // folder can be copied to another machine.
        let mut portable = self.clone();
        if let Some(base) = path.parent().filter(|b| !b.as_os_str().is_empty()) {
            portable.relativize_paths(base);
        }
        let json = serde_json::to_vec_pretty(&portable)?;
        // Write to a temp file and rename, so an interrupted save never corrupts the old file.
        let tmp = path.with_extension(format!("{FILE_EXTENSION}.tmp"));
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    fn relativize_paths(&mut self, base: &Path) {
        let fix = |p: &mut PathBuf| {
            if let Ok(rel) = p.strip_prefix(base) {
                *p = rel.to_path_buf();
            }
        };
        for item in &mut self.items {
            if let Some(path) = item.kind.path_mut() {
                fix(path);
            }
            if let Some(m) = &mut item.music {
                fix(&mut m.path);
            }
        }
        if let Some(p) = &mut self.overlays.logo.path {
            fix(p);
        }
    }

    /// Relative media paths are resolved against the folder that holds
    /// the `.dtshow` file.
    fn resolve_relative_paths(&mut self, base: &Path) {
        let fix = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        };
        for item in &mut self.items {
            if let Some(path) = item.kind.path_mut() {
                fix(path);
            }
            if let Some(m) = &mut item.music {
                fix(&mut m.path);
            }
        }
        if let Some(p) = &mut self.overlays.logo.path {
            fix(p);
        }
    }
}

/// Live position: item `index`, sub-step `step` (a PDF page, or part of one).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Cursor {
    pub index: usize,
    pub step: usize,
}

/// Number of steps in an item. PDFs have one per page or page part; `steps` is
/// `None` until the file has been read.
pub fn step_count(item: &Item, steps: Option<usize>) -> usize {
    match item.kind {
        ItemKind::Pdf { .. } => steps.unwrap_or(1).max(1),
        _ => 1,
    }
}

pub fn first_presentable(items: &[Item]) -> Option<usize> {
    items.iter().position(Item::is_presentable)
}

/// The next step; `None` at the end of the playlist.
pub fn next_cursor(
    items: &[Item],
    cur: Cursor,
    pages: impl Fn(&Item) -> Option<usize>,
) -> Option<Cursor> {
    let item = items.get(cur.index)?;
    if cur.step + 1 < step_count(item, pages(item)) {
        return Some(Cursor {
            index: cur.index,
            step: cur.step + 1,
        });
    }
    let idx = items
        .iter()
        .enumerate()
        .skip(cur.index + 1)
        .find(|(_, it)| it.is_presentable())?
        .0;
    Some(Cursor {
        index: idx,
        step: 0,
    })
}

/// The previous step; stepping back into a PDF lands on its last page.
pub fn prev_cursor(
    items: &[Item],
    cur: Cursor,
    pages: impl Fn(&Item) -> Option<usize>,
) -> Option<Cursor> {
    if cur.step > 0 && cur.index < items.len() {
        return Some(Cursor {
            index: cur.index,
            step: cur.step - 1,
        });
    }
    let idx = items[..cur.index.min(items.len())]
        .iter()
        .rposition(Item::is_presentable)?;
    let steps = step_count(&items[idx], pages(&items[idx]));
    Some(Cursor {
        index: idx,
        step: steps - 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Item> {
        vec![
            Item::new(
                "Mở đầu",
                ItemKind::Section {
                    color: [200, 60, 60],
                },
            ),
            Item::new("Chờ", ItemKind::default_countdown()),
            Item::new("Slide", ItemKind::pdf("a.pdf".into())),
            Item::new(
                "Phần 2",
                ItemKind::Section {
                    color: [60, 60, 200],
                },
            ),
            Item::new("Kết", ItemKind::default_text()),
        ]
    }

    fn pages(it: &Item) -> Option<usize> {
        matches!(it.kind, ItemKind::Pdf { .. }).then_some(3)
    }

    #[test]
    fn next_skips_sections_and_walks_pdf_pages() {
        let items = sample();
        let start = Cursor {
            index: first_presentable(&items).unwrap(),
            step: 0,
        };
        assert_eq!(start.index, 1);
        let mut seq = vec![start];
        let mut c = start;
        while let Some(n) = next_cursor(&items, c, pages) {
            seq.push(n);
            c = n;
        }
        let got: Vec<(usize, usize)> = seq.iter().map(|c| (c.index, c.step)).collect();
        assert_eq!(got, vec![(1, 0), (2, 0), (2, 1), (2, 2), (4, 0)]);
    }

    #[test]
    fn prev_enters_pdf_at_last_page_and_stops_at_start() {
        let items = sample();
        let c = prev_cursor(&items, Cursor { index: 4, step: 0 }, pages).unwrap();
        assert_eq!(c, Cursor { index: 2, step: 2 });
        let c = prev_cursor(&items, Cursor { index: 2, step: 0 }, pages).unwrap();
        assert_eq!(c, Cursor { index: 1, step: 0 });
        assert_eq!(
            prev_cursor(&items, Cursor { index: 1, step: 0 }, pages),
            None
        );
    }

    #[test]
    fn unknown_page_count_counts_as_one_step() {
        let items = sample();
        let n = next_cursor(&items, Cursor { index: 2, step: 0 }, |_| None).unwrap();
        assert_eq!(n, Cursor { index: 4, step: 0 });
    }

    #[test]
    fn show_round_trips_through_json_and_resolves_relative_paths() {
        let dir = std::env::temp_dir().join(format!("dtshow-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut show = Show {
            items: sample(),
            ..Show::default()
        };
        show.items.push(Item::new(
            "Ảnh",
            ItemKind::Image {
                path: "media/anh.png".into(),
                fit: Fit::Cover,
                auto_advance_secs: Some(4.0),
            },
        ));
        let file = dir.join("demo.dtshow");
        show.save(&file).unwrap();
        // Absolute paths inside the show's folder are written back as relative.
        let mut abs = Show::load(&file).unwrap();
        abs.save(&file).unwrap();
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(
            raw.contains("\"media/anh.png\""),
            "phải lưu đường dẫn tương đối: {raw}"
        );
        abs.items.clear();
        let loaded = Show::load(&file).unwrap();
        assert_eq!(loaded.items.len(), show.items.len());
        match &loaded.items.last().unwrap().kind {
            ItemKind::Image {
                path,
                fit,
                auto_advance_secs,
            } => {
                assert_eq!(path, &dir.join("media/anh.png"));
                assert_eq!(*fit, Fit::Cover);
                assert_eq!(*auto_advance_secs, Some(4.0));
            }
            other => panic!("sai loại mục: {other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn media_items_round_trip_and_old_files_get_defaults() {
        let json = r#"{"type":"video","path":"a.mp4","fit":"Cover"}"#;
        let kind: ItemKind = serde_json::from_str(json).unwrap();
        assert_eq!(
            kind,
            ItemKind::Video {
                path: "a.mp4".into(),
                fit: Fit::Cover,
                volume: 1.0,
                looping: false,
                auto_advance: false,
            }
        );
        let audio = ItemKind::audio("b.m4a".into());
        let back: ItemKind = serde_json::from_str(&serde_json::to_string(&audio).unwrap()).unwrap();
        assert_eq!(back, audio);
    }

    #[test]
    fn from_path_detects_kind_by_extension() {
        assert!(matches!(
            Item::from_path(Path::new("x/Slide.PDF")).unwrap().kind,
            ItemKind::Pdf { .. }
        ));
        assert!(matches!(
            Item::from_path(Path::new("x/a.jpeg")).unwrap().kind,
            ItemKind::Image { .. }
        ));
        assert!(matches!(
            Item::from_path(Path::new("x/clip.MOV")).unwrap().kind,
            ItemKind::Video { .. }
        ));
        match Item::from_path(Path::new("x/nhac.mp3")).unwrap().kind {
            ItemKind::Audio { background, .. } => {
                assert!(background, "nhạc thả vào mặc định là nhạc nền")
            }
            other => panic!("sai loại mục: {other:?}"),
        }
        assert!(Item::from_path(Path::new("x/a.xyz")).is_none());
        assert!(Item::from_path(Path::new("x/phim.mkv")).is_none());
    }

    #[test]
    fn documents_become_pdf_items_with_a_fitting_view() {
        let kind = |p: &str| Item::from_path(Path::new(p)).unwrap().kind;
        match kind("x/Báo cáo.docx") {
            ItemKind::Pdf { view, rotation, .. } => {
                assert_eq!(view, PageView::Width, "văn bản A4 mặc định vừa chiều ngang");
                assert_eq!(rotation, 0);
            }
            other => panic!("sai loại mục: {other:?}"),
        }
        for p in [
            "x/Slide.PPTX",
            "x/a.key",
            "x/b.xlsx",
            "x/c.numbers",
            "x/d.pdf",
        ] {
            assert!(
                matches!(
                    kind(p),
                    ItemKind::Pdf {
                        view: PageView::Page,
                        ..
                    }
                ),
                "{p}"
            );
        }
        assert_eq!(kind("x/Slide.pptx").label(), "Trình chiếu");
        assert_eq!(kind("x/a.xlsx").label(), "Bảng tính");
        assert_eq!(kind("x/a.pdf").label(), "PDF");

        let filters = file_dialog_filters();
        let all = &filters[0].1;
        for ext in [
            "pdf", "pptx", "key", "docx", "xlsx", "png", "heic", "mov", "mp3",
        ] {
            assert!(all.contains(&ext), "{ext}");
        }
    }

    #[test]
    fn old_pdf_items_and_attached_music_round_trip() {
        let kind: ItemKind = serde_json::from_str(r#"{"type":"pdf","path":"a.pdf"}"#).unwrap();
        assert_eq!(
            kind,
            ItemKind::Pdf {
                path: "a.pdf".into(),
                view: PageView::Page,
                rotation: 0,
                play_in_app: true,
                player: DeckPlayer::Auto,
            }
        );
        let mut item = Item::new("Ảnh", ItemKind::default_text());
        let json = serde_json::to_string(&item).unwrap();
        assert!(!json.contains("music"), "không ghi trường rỗng: {json}");
        item.music = Some(ItemMusic::new("nhac.mp3".into()));
        let back: Item = serde_json::from_str(&serde_json::to_string(&item).unwrap()).unwrap();
        assert_eq!(back, item);
        assert_eq!(back.music_track(), Some((Path::new("nhac.mp3"), 1.0, true)));
        // Old music fields default to looping and playing on.
        let m: ItemMusic = serde_json::from_str(r#"{"path":"a.mp3"}"#).unwrap();
        assert!(m.looping && m.keep_playing);
    }

    #[test]
    fn page_cuts_split_portrait_pages() {
        let a4 = [595.0, 842.0];
        let slide = [960.0, 540.0];
        let whole = |page| PageCut {
            page,
            y0: 0.0,
            y1: 1.0,
        };
        assert_eq!(
            page_cuts(&[a4, slide], PageView::Page, 0),
            vec![whole(0), whole(1)]
        );
        let halves = page_cuts(&[a4, slide], PageView::Halves, 0);
        assert_eq!(halves.len(), 3, "trang ngang không chia đôi");
        assert_eq!((halves[0].y0, halves[0].y1), (0.0, 0.5));
        assert_eq!((halves[1].y0, halves[1].y1), (0.5, 1.0));
        assert_eq!(halves[2], whole(1));

        // A4 at full width is about 2.5 screens tall: three overlapping bands.
        let width = page_cuts(&[a4, slide], PageView::Width, 0);
        assert_eq!(width.len(), 4);
        let band = (595.0 / CANVAS_ASPECT) / 842.0;
        assert_eq!(width[0].y0, 0.0);
        assert!((width[2].y1 - 1.0).abs() < 1e-5, "dải cuối chạm đáy trang");
        for c in &width[..3] {
            assert!((c.y1 - c.y0 - band).abs() < 1e-5);
        }
        assert!(width[1].y0 < width[0].y1, "các dải chồng lên nhau một chút");
        assert_eq!(width[3], whole(1));

        // Rotated a quarter turn, the A4 page is landscape: no halves, and at full
        // width it is only a little taller than the screen (two bands).
        assert_eq!(page_cuts(&[a4], PageView::Halves, 270), vec![whole(0)]);
        let turned = page_cuts(&[a4], PageView::Width, 90);
        assert_eq!(turned.len(), 2);
        assert_eq!((turned[0].y0, turned[1].y1), (0.0, 1.0));
        // A 16:9 slide fits as it is in every view.
        assert_eq!(page_cuts(&[slide], PageView::Width, 0), vec![whole(0)]);
        assert_eq!(page_cuts(&[], PageView::Width, 0), vec![whole(0)]);
    }
}
