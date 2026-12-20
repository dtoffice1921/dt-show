//! Still media cache: decodes on a worker thread, uploads to the GPU on the UI thread.
//!
//! The UI never waits on decoding: the first request for a file returns `None`,
//! the worker calls `request_repaint` when done and the next frame has the image.
//! Live video and audio are in `playback`, which this struct owns so painting code
//! reaches both through one handle.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::codec::{self, MAX_TEXTURE_SIDE, PDF_RENDER_SIDE, POSTER_SIDE, PdfFile};
use crate::playback::Playback;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Image,
    /// PDF page (0-based).
    Page(usize),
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
    pub fn pdf_page(path: &Path, page: usize) -> Self {
        Self {
            path: path.to_path_buf(),
            part: Part::Page(page),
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

#[derive(Default)]
struct Decoded {
    image: Option<ColorImage>,
    pages: Option<usize>,
    duration: Option<f64>,
}

struct Job {
    key: MediaKey,
    result: Result<Decoded, String>,
}

pub struct Media {
    slots: HashMap<MediaKey, Slot>,
    page_counts: HashMap<PathBuf, usize>,
    durations: HashMap<PathBuf, f64>,
    folder_cache: HashMap<PathBuf, Arc<Vec<PathBuf>>>,
    tx: Sender<MediaKey>,
    rx: Receiver<Job>,
    pub playback: Playback,
}

impl Media {
    pub fn new(ctx: &egui::Context) -> Self {
        let (req_tx, req_rx) = channel::<MediaKey>();
        let (res_tx, res_rx) = channel::<Job>();
        let repaint = ctx.clone();
        std::thread::Builder::new()
            .name("media-decoder".into())
            .spawn(move || {
                // Keep opened PDFs so page flips do not re-parse the file.
                let mut pdfs: HashMap<PathBuf, PdfFile> = HashMap::new();
                while let Ok(key) = req_rx.recv() {
                    let result = decode(&key, &mut pdfs);
                    if res_tx.send(Job { key, result }).is_err() {
                        break;
                    }
                    repaint.request_repaint();
                }
            })
            .expect("không tạo được luồng giải mã");
        Self {
            slots: HashMap::new(),
            page_counts: HashMap::new(),
            durations: HashMap::new(),
            folder_cache: HashMap::new(),
            tx: req_tx,
            rx: res_rx,
            playback: Playback::new(),
        }
    }

    /// Collects finished decodes. Call once per frame.
    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(Job { key, result }) = self.rx.try_recv() {
            let slot = match result {
                Ok(d) => {
                    if let Some(n) = d.pages {
                        self.page_counts.insert(key.path.clone(), n);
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
            self.slots.insert(key, slot);
        }
    }

    fn request(&mut self, key: &MediaKey) {
        if !self.slots.contains_key(key) {
            self.slots.insert(key.clone(), Slot::Loading);
            let _ = self.tx.send(key.clone());
        }
    }

    /// Texture for a file, or `None` while loading, on error, or for audio.
    pub fn texture(&mut self, key: &MediaKey) -> Option<&TextureHandle> {
        self.request(key);
        match self.slots.get(key) {
            Some(Slot::Ready(t)) => t.as_ref(),
            _ => None,
        }
    }

    pub fn error(&self, key: &MediaKey) -> Option<&str> {
        match self.slots.get(key) {
            Some(Slot::Failed(e)) => Some(e),
            _ => None,
        }
    }

    /// Preloads (e.g. the next page) so transitions never show an empty frame.
    pub fn prefetch(&mut self, key: &MediaKey) {
        self.request(key);
    }

    pub fn page_count(&self, path: &Path) -> Option<usize> {
        self.page_counts.get(path).copied()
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
        self.slots.retain(|k, _| k.path != path);
        self.page_counts.remove(path);
        self.durations.remove(path);
        self.folder_cache.remove(path);
    }
}

fn decode(key: &MediaKey, pdfs: &mut HashMap<PathBuf, PdfFile>) -> Result<Decoded, String> {
    match key.part {
        Part::Image => Ok(Decoded {
            image: Some(codec::decode_image(&key.path, MAX_TEXTURE_SIDE)?),
            ..Decoded::default()
        }),
        Part::Page(page) => {
            if !pdfs.contains_key(&key.path) {
                pdfs.insert(key.path.clone(), PdfFile::open(&key.path)?);
            }
            let pdf = &pdfs[&key.path];
            Ok(Decoded {
                image: Some(pdf.render(page, PDF_RENDER_SIDE)?),
                pages: Some(pdf.page_count()),
                ..Decoded::default()
            })
        }
        Part::Probe => {
            let probe = codec::probe_media(&key.path, POSTER_SIDE)?;
            Ok(Decoded {
                image: probe.poster,
                duration: probe.duration,
                ..Decoded::default()
            })
        }
    }
}
