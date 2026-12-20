//! Pure-Rust decoders for Linux and Windows development builds.

use std::path::Path;
use std::sync::Arc;

use egui::ColorImage;

pub fn decode_image(path: &Path, max_side: u32) -> Result<ColorImage, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let img = if img.width().max(img.height()) > max_side {
        let (w, h) = super::fit_within(img.width(), img.height(), max_side);
        img.resize_exact(w, h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

pub struct Pdf {
    pdf: hayro::hayro_syntax::Pdf,
}

impl Pdf {
    pub fn open(path: &Path) -> Result<Self, String> {
        let data = Arc::new(std::fs::read(path).map_err(|e| e.to_string())?);
        let pdf =
            hayro::hayro_syntax::Pdf::new(data).map_err(|e| format!("PDF không hợp lệ: {e:?}"))?;
        Ok(Self { pdf })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Page size in points as viewers show it (the page's own rotation applied).
    pub fn page_size(&self, page: usize) -> [f32; 2] {
        self.pdf
            .pages()
            .get(page)
            .map(|p| {
                let (w, h) = p.render_dimensions();
                [w, h]
            })
            .unwrap_or([0.0, 0.0])
    }

    pub fn render(&self, page: usize, longest_side: u32) -> Result<ColorImage, String> {
        use hayro::hayro_interpret::InterpreterSettings;
        let pages = self.pdf.pages();
        let p = pages
            .get(page)
            .ok_or_else(|| format!("không có trang {}", page + 1))?;
        let (w, h) = p.render_dimensions();
        let scale = (longest_side as f32 / w.max(h).max(1.0)).clamp(0.5, 8.0);
        let pixmap = hayro::render(
            p,
            &hayro::RenderCache::new(),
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
        Ok(ColorImage::from_rgba_premultiplied(
            size,
            pixmap.data_as_u8_slice(),
        ))
    }
}

pub fn probe_media(_path: &Path, _max_side: u32) -> Result<super::MediaProbe, String> {
    if crate::playback::fake_media_enabled() {
        return Ok(super::MediaProbe {
            poster: None,
            duration: Some(12.0),
        });
    }
    Err(crate::playback::UNSUPPORTED.into())
}
