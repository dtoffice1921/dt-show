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
}

impl Item {
    pub fn new(title: impl Into<String>, kind: ItemKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            kind,
            notes: String::new(),
            transition: Transition::default(),
        }
    }

    /// Builds the matching item for a path (files or folders dropped on the window).
    pub fn from_path(path: &Path) -> Option<Self> {
        let title = path
            .file_stem()
            .or_else(|| path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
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
        let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
        if ext == "pdf" {
            return Some(Self::new(
                title,
                ItemKind::Pdf {
                    path: path.to_path_buf(),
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

pub fn is_image_extension(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "tif" | "tiff"
    )
}

/// Containers AVFoundation plays.
pub fn is_video_extension(ext: &str) -> bool {
    matches!(ext, "mp4" | "m4v" | "mov")
}

pub fn is_audio_extension(ext: &str) -> bool {
    matches!(
        ext,
        "mp3" | "m4a" | "aac" | "wav" | "aif" | "aiff" | "caf" | "flac"
    )
}

/// Every extension the add-files dialog offers.
pub const MEDIA_EXTENSIONS: [&str; 21] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "tif", "tiff", "pdf", "mp4", "m4v", "mov",
    "mp3", "m4a", "aac", "wav", "aif", "aiff", "caf", "flac",
];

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
    /// Each page is a step: Next flips pages, then moves to the next item.
    Pdf {
        path: PathBuf,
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
            ItemKind::Pdf { .. } => "PDF",
            ItemKind::Text { .. } => "Chữ",
            ItemKind::Countdown { .. } => "Đếm ngược",
            ItemKind::Clock { .. } => "Đồng hồ",
            ItemKind::Whiteboard { .. } => "Bảng trắng",
            ItemKind::Blank { .. } => "Màn trống",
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
            ItemKind::Video { .. } => "🎬",
            ItemKind::Audio { .. } => "♪",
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
            | ItemKind::Pdf { path }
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
        }
        if let Some(p) = &mut self.overlays.logo.path {
            fix(p);
        }
    }
}

/// Live position: item `index`, sub-step `step` (PDF page).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Cursor {
    pub index: usize,
    pub step: usize,
}

/// Number of steps in an item. PDFs have one per page; `page_count` is `None` until known.
pub fn step_count(item: &Item, page_count: Option<usize>) -> usize {
    match item.kind {
        ItemKind::Pdf { .. } => page_count.unwrap_or(1).max(1),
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
            Item::new(
                "Slide",
                ItemKind::Pdf {
                    path: "a.pdf".into(),
                },
            ),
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
        assert!(Item::from_path(Path::new("x/a.txt")).is_none());
    }
}
