//! Still media cache: decodes on a worker thread, uploads to the GPU on the UI thread.
//!
//! The UI never waits on decoding: the first request for a file returns `None`,
//! the worker calls `request_repaint` when done and the next frame has the image.
//! Documents (PowerPoint, Word…) are converted to PDF on a second thread first, so a
//! slow conversion never holds up images. Textures not drawn for a while are dropped
//! once the cache passes its memory budget.
//! Live video and audio are in `playback`, which this struct owns so painting code
//! reaches both through one handle.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::codec::{self, MAX_TEXTURE_SIDE, PDF_HIRES_SIDE, PDF_RENDER_SIDE, POSTER_SIDE, PdfFile};
use crate::convert;
use crate::model::{PageCut, PageView, page_cuts};
use crate::playback::Playback;

/// GPU memory the still-image cache may hold before it drops textures not drawn in
/// the last frames.
const TEXTURE_BUDGET: usize = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Image,
    /// PDF page (0-based); `hires` renders it at `PDF_HIRES_SIDE`.
    Page {
        page: usize,
        hires: bool,
    },
    /// Poster frame and duration of a video or audio file.
    Probe,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaKey {
    pub path: PathBuf,
    pub part: Part,
}

impl MediaKey {
    pub fn image(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            part: Part::Image,
        }
    }
    pub fn pdf_page(path: &Path, page: usize, hires: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            part: Part::Page { page, hires },
        }
    }
    pub fn probe(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            part: Part::Probe,
        }
    }
}

enum Slot {
    Loading,
    /// `None` for files with nothing to show (audio).
    Ready(Option<TextureHandle>),
    Failed(String),
}

struct Entry {
    slot: Slot,
    /// Frame number of the last time it was drawn or prefetched.
    used: u64,
    bytes: usize,
}

#[derive(Default)]
struct Decoded {
    image: Option<ColorImage>,
    page_sizes: Option<Vec<[f32; 2]>>,
    duration: Option<f64>,
}

struct Request {
    key: MediaKey,
    /// The file to read: the key's path, or the PDF a document was converted to.
    source: PathBuf,
}

struct Job {
    key: MediaKey,
    result: Result<Decoded, String>,
}

type CutsKey = (PathBuf, PageView, u16);

/// Where a document is in its conversion to PDF.
enum Doc {
    Converting,
    Ready(PathBuf),
    Failed(String),
}

pub struct Media {
    entries: HashMap<MediaKey, Entry>,
    page_sizes: HashMap<PathBuf, Arc<Vec<[f32; 2]>>>,
    /// Steps of a PDF item per (file, view, rotation), derived from `page_sizes`.
    cuts: RefCell<HashMap<CutsKey, Arc<Vec<PageCut>>>>,
    durations: HashMap<PathBuf, f64>,
    folder_cache: HashMap<PathBuf, Arc<Vec<PathBuf>>>,
    docs: HashMap<PathBuf, Doc>,
    tx: Sender<Request>,
    rx: Receiver<Job>,
    convert_tx: Sender<PathBuf>,
    convert_rx: Receiver<(PathBuf, Result<PathBuf, String>)>,
    frame: u64,
    bytes: usize,
    pub playback: Playback,
    /// Live pictures of open windows ("Cửa sổ đang mở" items).
    pub windows: crate::capture::Capturer,
}

impl Media {
    pub fn new(ctx: &egui::Context) -> Self {
        let (req_tx, req_rx) = channel::<Request>();
        let (res_tx, res_rx) = channel::<Job>();
        let repaint = ctx.clone();
        std::thread::Builder::new()
            .name("media-decoder".into())
            .spawn(move || {
                // Keep opened PDFs so page flips do not re-parse the file.
                let mut pdfs: HashMap<PathBuf, PdfFile> = HashMap::new();
                while let Ok(req) = req_rx.recv() {
                    let result = decode(&req, &mut pdfs);
                    if res_tx
                        .send(Job {
                            key: req.key,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                    repaint.request_repaint();
                }
            })
            .expect("không tạo được luồng giải mã");

        let (conv_tx, conv_req_rx) = channel::<PathBuf>();
        let (conv_res_tx, conv_rx) = channel();
        let repaint = ctx.clone();
        std::thread::Builder::new()
            .name("document-converter".into())
            .spawn(move || {
                while let Ok(path) = conv_req_rx.recv() {
                    let result = convert::to_pdf(&path);
                    if conv_res_tx.send((path, result)).is_err() {
                        break;
                    }
                    repaint.request_repaint();
                }
            })
            .expect("không tạo được luồng chuyển đổi tài liệu");

        Self {
            entries: HashMap::new(),
            page_sizes: HashMap::new(),
            cuts: RefCell::new(HashMap::new()),
            durations: HashMap::new(),
            folder_cache: HashMap::new(),
            docs: HashMap::new(),
            tx: req_tx,
            rx: res_rx,
            convert_tx: conv_tx,
            convert_rx: conv_rx,
            frame: 0,
            bytes: 0,
            playback: Playback::new(),
            windows: crate::capture::Capturer::new(ctx),
        }
    }

    /// Collects finished decodes and conversions. Call once per frame.
    pub fn pump(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        self.windows.pump(ctx);
        while let Ok((path, result)) = self.convert_rx.try_recv() {
            let doc = match result {
                Ok(pdf) => Doc::Ready(pdf),
                Err(e) => Doc::Failed(e),
            };
            self.docs.insert(path, doc);
        }
        while let Ok(Job { key, result }) = self.rx.try_recv() {
            let slot = match result {
                Ok(d) => {
                    if let Some(sizes) = d.page_sizes {
                        self.page_sizes.insert(key.path.clone(), Arc::new(sizes));
                        self.cuts.borrow_mut().retain(|(p, _, _), _| *p != key.path);
                    }
                    if let Some(s) = d.duration {
                        self.durations.insert(key.path.clone(), s);
                    }
                    Slot::Ready(d.image.map(|image| {
                        let name = format!("{}#{:?}", key.path.display(), key.part);
                        ctx.load_texture(name, image, TextureOptions::LINEAR)
                    }))
                }
                Err(e) => {
                    log::warn!("không nạp được {}: {e}", key.path.display());
                    Slot::Failed(e)
                }
            };
            let bytes = match &slot {
                Slot::Ready(Some(t)) => t.resolution()[0] * t.resolution()[1] * 4,
                _ => 0,
            };
            // Only requests still waiting get a result (an invalidated one is dropped).
            if let Some(entry) = self.entries.get_mut(&key)
                && matches!(entry.slot, Slot::Loading)
            {
                entry.slot = slot;
                entry.bytes = bytes;
                self.bytes += bytes;
            }
        }
        self.evict();
    }

    /// Drops the least recently drawn textures while over budget, keeping anything
    /// drawn in the last two frames.
    fn evict(&mut self) {
        if self.bytes <= TEXTURE_BUDGET {
            return;
        }
        let mut old: Vec<(u64, MediaKey)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.bytes > 0 && e.used + 2 < self.frame)
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        old.sort_by_key(|(used, _)| *used);
        for (_, key) in old {
            if self.bytes <= TEXTURE_BUDGET * 3 / 4 {
                break;
            }
            if let Some(e) = self.entries.remove(&key) {
                self.bytes -= e.bytes;
            }
        }
    }

    fn request(&mut self, key: &MediaKey) {
        if let Some(e) = self.entries.get_mut(key) {
            e.used = self.frame;
            return;
        }
        let source =
            if matches!(key.part, Part::Page { .. }) && convert::needs_conversion(&key.path) {
                match self.docs.get(&key.path) {
                    Some(Doc::Ready(pdf)) => pdf.clone(),
                    Some(Doc::Failed(e)) => {
                        let e = e.clone();
                        self.insert(key, Slot::Failed(e));
                        return;
                    }
                    Some(Doc::Converting) => return,
                    None => {
                        self.docs.insert(key.path.clone(), Doc::Converting);
                        let _ = self.convert_tx.send(key.path.clone());
                        return;
                    }
                }
            } else {
                key.path.clone()
            };
        self.insert(key, Slot::Loading);
        let _ = self.tx.send(Request {
            key: key.clone(),
            source,
        });
    }

    fn insert(&mut self, key: &MediaKey, slot: Slot) {
        self.entries.insert(
            key.clone(),
            Entry {
                slot,
                used: self.frame,
                bytes: 0,
            },
        );
    }

    /// Texture for a file, or `None` while loading, on error, or for audio.
    pub fn texture(&mut self, key: &MediaKey) -> Option<&TextureHandle> {
        self.request(key);
        match self.entries.get(key).map(|e| &e.slot) {
            Some(Slot::Ready(t)) => t.as_ref(),
            _ => None,
        }
    }

    /// A PDF page at the wanted sharpness, falling back to the other resolution
    /// while the wanted one is still rendering.
    pub fn page_texture(&mut self, path: &Path, page: usize, hires: bool) -> Option<TextureHandle> {
        let wanted = MediaKey::pdf_page(path, page, hires);
        if let Some(t) = self.texture(&wanted) {
            return Some(t.clone());
        }
        let other = MediaKey::pdf_page(path, page, !hires);
        match self.entries.get_mut(&other) {
            Some(Entry {
                slot: Slot::Ready(Some(t)),
                used,
                ..
            }) => {
                *used = self.frame;
                Some(t.clone())
            }
            // Nothing to show yet: the standard render arrives sooner.
            _ if hires => self.texture(&other).cloned(),
            _ => None,
        }
    }

    pub fn error(&self, key: &MediaKey) -> Option<&str> {
        if let Some(Doc::Failed(e)) = self.docs.get(&key.path) {
            return Some(e);
        }
        match self.entries.get(key).map(|e| &e.slot) {
            Some(Slot::Failed(e)) => Some(e),
            _ => None,
        }
    }

    /// The file is a document still being converted to PDF.
    pub fn converting(&self, path: &Path) -> bool {
        matches!(self.docs.get(path), Some(Doc::Converting))
    }

    /// Preloads (e.g. the next page) so transitions never show an empty frame.
    pub fn prefetch(&mut self, key: &MediaKey) {
        self.request(key);
    }

    /// Page sizes of a PDF in points, once its first page has been read.
    pub fn page_sizes(&self, path: &Path) -> Option<Arc<Vec<[f32; 2]>>> {
        self.page_sizes.get(path).cloned()
    }

    pub fn page_count(&self, path: &Path) -> Option<usize> {
        self.page_sizes.get(path).map(|s| s.len())
    }

    /// The steps of a PDF item: pages, or parts of pages. `None` until the file has
    /// been read.
    pub fn page_cuts(
        &self,
        path: &Path,
        view: PageView,
        rotation: u16,
    ) -> Option<Arc<Vec<PageCut>>> {
        let sizes = self.page_sizes.get(path)?;
        let key = (path.to_path_buf(), view, rotation);
        Some(
            self.cuts
                .borrow_mut()
                .entry(key)
                .or_insert_with(|| Arc::new(page_cuts(sizes, view, rotation)))
                .clone(),
        )
    }

    /// Length of a video or audio file in seconds; starts probing it on first use.
    pub fn duration(&mut self, path: &Path) -> Option<f64> {
        self.request(&MediaKey::probe(path));
        self.durations.get(path).copied()
    }

    pub fn folder_images(&mut self, dir: &Path) -> Arc<Vec<PathBuf>> {
        self.folder_cache
            .entry(dir.to_path_buf())
            .or_insert_with(|| Arc::new(crate::model::list_folder_images(dir)))
            .clone()
    }

    /// Drops cached data (file replaced, or the user pressed reload).
    pub fn invalidate(&mut self, path: &Path) {
        let mut freed = 0;
        self.entries.retain(|k, e| {
            let keep = k.path != path;
            if !keep {
                freed += e.bytes;
            }
            keep
        });
        self.bytes -= freed;
        self.page_sizes.remove(path);
        self.cuts.borrow_mut().retain(|(p, _, _), _| p != path);
        self.durations.remove(path);
        self.folder_cache.remove(path);
        if !matches!(self.docs.get(path), Some(Doc::Converting)) {
            self.docs.remove(path);
        }
    }
}

fn decode(req: &Request, pdfs: &mut HashMap<PathBuf, PdfFile>) -> Result<Decoded, String> {
    let path = &req.source;
    match req.key.part {
        Part::Image => Ok(Decoded {
            image: Some(codec::decode_image(path, MAX_TEXTURE_SIDE)?),
            ..Decoded::default()
        }),
        Part::Page { page, hires } => {
            if !pdfs.contains_key(path) {
                pdfs.insert(path.clone(), PdfFile::open(path)?);
            }
            let pdf = &pdfs[path];
            let side = if hires {
                PDF_HIRES_SIDE
            } else {
                PDF_RENDER_SIDE
            };
            Ok(Decoded {
                image: Some(pdf.render(page, side)?),
                page_sizes: Some(pdf.page_sizes()),
                ..Decoded::default()
            })
        }
        Part::Probe => {
            let probe = codec::probe_media(path, POSTER_SIDE)?;
            Ok(Decoded {
                image: probe.poster,
                duration: probe.duration,
                ..Decoded::default()
            })
        }
    }
}
