//! Decodes images and renders PDF pages on a worker thread; uploads to the GPU on the UI thread.
//!
//! The UI never waits on decoding: the first request for a file returns `None`,
//! the worker calls `request_repaint` when done and the next frame has the image.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{ColorImage, TextureHandle, TextureOptions};

/// Longest texture side uploaded to the GPU; sharp enough for 4K output.
const MAX_TEXTURE_SIDE: u32 = 3840;
/// Longest side when rasterizing a PDF page.
const PDF_RENDER_SIDE: f32 = 2400.0;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaKey {
    pub path: PathBuf,
    /// PDF page (0-based); `None` for plain images.
    pub page: Option<usize>,
}

impl MediaKey {
    pub fn image(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            page: None,
        }
    }
    pub fn pdf_page(path: &Path, page: usize) -> Self {
        Self {
            path: path.to_path_buf(),
            page: Some(page),
        }
    }
}

enum Slot {
    Loading,
    Ready(TextureHandle),
    Failed(String),
}

struct Decoded {
    key: MediaKey,
    result: Result<(ColorImage, Option<usize>), String>,
}

pub struct Media {
    slots: HashMap<MediaKey, Slot>,
    page_counts: HashMap<PathBuf, usize>,
    folder_cache: HashMap<PathBuf, Arc<Vec<PathBuf>>>,
    tx: Sender<MediaKey>,
    rx: Receiver<Decoded>,
}

impl Media {
    pub fn new(ctx: &egui::Context) -> Self {
        let (req_tx, req_rx) = channel::<MediaKey>();
        let (res_tx, res_rx) = channel::<Decoded>();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("media-decoder".into())
            .spawn(move || {
                // Keep opened PDFs so page flips do not re-read the file.
                let mut pdfs: HashMap<PathBuf, Arc<Vec<u8>>> = HashMap::new();
                while let Ok(key) = req_rx.recv() {
                    let result = decode(&key, &mut pdfs);
                    if res_tx.send(Decoded { key, result }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("không tạo được luồng giải mã");
        Self {
            slots: HashMap::new(),
            page_counts: HashMap::new(),
            folder_cache: HashMap::new(),
            tx: req_tx,
            rx: res_rx,
        }
    }

    /// Collects finished decodes. Call once per frame.
    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(Decoded { key, result }) = self.rx.try_recv() {
            let slot = match result {
                Ok((image, pages)) => {
                    if let Some(n) = pages {
                        self.page_counts.insert(key.path.clone(), n);
                    }
                    let name = format!("{}#{:?}", key.path.display(), key.page);
                    Slot::Ready(ctx.load_texture(name, image, TextureOptions::LINEAR))
                }
                Err(e) => {
                    log::warn!("không nạp được {}: {e}", key.path.display());
                    Slot::Failed(e)
                }
            };
            self.slots.insert(key, slot);
        }
    }

    /// Texture for a file, or `None` while loading or on error.
    pub fn texture(&mut self, key: &MediaKey) -> Option<&TextureHandle> {
        if !self.slots.contains_key(key) {
            self.slots.insert(key.clone(), Slot::Loading);
            let _ = self.tx.send(key.clone());
        }
        match self.slots.get(key) {
            Some(Slot::Ready(t)) => Some(t),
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
        let _ = self.texture(key);
    }

    pub fn page_count(&self, path: &Path) -> Option<usize> {
        self.page_counts.get(path).copied()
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
        self.folder_cache.remove(path);
    }
}

fn decode(
    key: &MediaKey,
    pdfs: &mut HashMap<PathBuf, Arc<Vec<u8>>>,
) -> Result<(ColorImage, Option<usize>), String> {
    match key.page {
        None => decode_image(&key.path).map(|img| (img, None)),
        Some(page) => {
            let data = match pdfs.get(&key.path) {
                Some(d) => d.clone(),
                None => {
                    let d = Arc::new(std::fs::read(&key.path).map_err(|e| e.to_string())?);
                    pdfs.insert(key.path.clone(), d.clone());
                    d
                }
            };
            render_pdf_page(data, page).map(|(img, n)| (img, Some(n)))
        }
    }
}

fn decode_image(path: &Path) -> Result<ColorImage, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let img = if img.width().max(img.height()) > MAX_TEXTURE_SIDE {
        img.resize(
            MAX_TEXTURE_SIDE,
            MAX_TEXTURE_SIDE,
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

/// Renders one PDF page with hayro (pure Rust, no native library needed).
/// Returns the image and the total page count.
pub fn render_pdf_page(data: Arc<Vec<u8>>, page: usize) -> Result<(ColorImage, usize), String> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;

    let pdf = Pdf::new(data).map_err(|e| format!("PDF không hợp lệ: {e:?}"))?;
    let pages = pdf.pages();
    let count = pages.len();
    let p = pages
        .get(page)
        .ok_or_else(|| format!("không có trang {}", page + 1))?;
    let (w, h) = p.render_dimensions();
    let scale = (PDF_RENDER_SIDE / w.max(h).max(1.0)).clamp(0.5, 8.0);
    let cache = hayro::RenderCache::new();
    let pixmap = hayro::render(
        p,
        &cache,
        &InterpreterSettings::default(),
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let size = [pixmap.width() as usize, pixmap.height() as usize];
    // Opaque white background, so premultiplied equals unmultiplied here.
    Ok((
        ColorImage::from_rgba_premultiplied(size, pixmap.data_as_u8_slice()),
        count,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Minimal PDF; every page fills a red rectangle in the middle.
    pub(crate) fn tiny_pdf(pages: usize) -> Vec<u8> {
        let mut objs: Vec<String> = Vec::new();
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
        objs.push("<< /Type /Catalog /Pages 2 0 R >>".into());
        objs.push(format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} >>",
            kids.join(" ")
        ));
        for i in 0..pages {
            let content = "1 0 0 rg 200 150 400 300 re f";
            objs.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 600] /Contents {} 0 R >>",
                4 + i * 2
            ));
            objs.push(format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for off in offsets {
            out.extend(format!("{off:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .bytes(),
        );
        out
    }

    #[test]
    fn renders_pdf_page_and_reports_page_count() {
        let (img, count) = render_pdf_page(Arc::new(tiny_pdf(2)), 1).unwrap();
        assert_eq!(count, 2);
        let [w, h] = img.resolution();
        assert_eq!(
            (w, h),
            (2400, 1800),
            "trang 800×600 phóng tới cạnh dài 2400"
        );
        let px = |x: usize, y: usize| img.pixels()[y * w + x];
        assert_eq!(px(5, 5), egui::Color32::WHITE, "nền trang trắng");
        let c = px(w / 2, h / 2);
        assert!(
            c.r() > 200 && c.g() < 40 && c.b() < 40,
            "giữa trang phải đỏ, được {c:?}"
        );
        assert!(render_pdf_page(Arc::new(tiny_pdf(2)), 5).is_err());
    }
}
