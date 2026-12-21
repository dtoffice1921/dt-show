//! Still-image decoding: photos, PDF pages and video poster frames.
//!
//! macOS uses the system frameworks (ImageIO, CoreGraphics, AVFoundation): no decoder
//! code ships in the app, decoding is hardware assisted where the OS can, and EXIF
//! orientation, HEIC and every PDF feature come for free. Other platforms (Linux
//! development builds) use the pure-Rust `image` and `hayro` crates.
//!
//! Every function here is blocking and runs on the media worker thread.

#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
use apple as backend;
#[cfg(target_os = "macos")]
pub use apple::scaled_cgimage;

#[cfg(not(target_os = "macos"))]
mod portable;
#[cfg(not(target_os = "macos"))]
use portable as backend;

use std::path::Path;

use egui::ColorImage;

/// Longest texture side uploaded to the GPU; sharp enough for 4K output.
pub const MAX_TEXTURE_SIDE: u32 = 3840;
/// Longest side when rasterizing a PDF page.
pub const PDF_RENDER_SIDE: u32 = 2400;
/// Longest side of a sharper PDF page render, used when the page is shown enlarged
/// (zoomed in, fitted to width or split in halves).
pub const PDF_HIRES_SIDE: u32 = 4096;
/// Longest side of a video poster frame (previews only).
pub const POSTER_SIDE: u32 = 960;

/// Decodes an image file, downscaled so its longest side is at most `max_side`.
pub fn decode_image(path: &Path, max_side: u32) -> Result<ColorImage, String> {
    backend::decode_image(path, max_side)
}

/// An opened PDF, kept by the worker so page flips do not re-parse the file.
pub struct PdfFile(backend::Pdf);

impl PdfFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        backend::Pdf::open(path).map(Self)
    }

    pub fn page_count(&self) -> usize {
        self.0.page_count()
    }

    /// Size of every page in points, as displayed.
    pub fn page_sizes(&self) -> Vec<[f32; 2]> {
        (0..self.page_count())
            .map(|i| self.0.page_size(i))
            .collect()
    }

    /// Renders a 0-based page on white, longest side `longest_side` pixels.
    pub fn render(&self, page: usize, longest_side: u32) -> Result<ColorImage, String> {
        if page >= self.page_count() {
            return Err(format!("không có trang {}", page + 1));
        }
        self.0.render(page, longest_side)
    }
}

/// What a video or audio file holds, read without playing it.
pub struct MediaProbe {
    /// A frame from early in the video; `None` for audio.
    pub poster: Option<ColorImage>,
    /// Length in seconds, when the container says.
    pub duration: Option<f64>,
}

/// Reads the duration and, for video, a poster frame.
pub fn probe_media(path: &Path, max_side: u32) -> Result<MediaProbe, String> {
    if !path.is_file() {
        return Err("không tìm thấy tệp".into());
    }
    backend::probe_media(path, max_side)
}

/// Size that fits `w`×`h` inside a `max_side` square, keeping the aspect ratio.
pub fn fit_within(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let longest = w.max(h);
    if longest <= max_side || longest == 0 {
        return (w, h);
    }
    let scale = max_side as f64 / longest as f64;
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    pub(crate) fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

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

    fn close(c: egui::Color32, rgb: [u8; 3], tol: i32) -> bool {
        (c.r() as i32 - rgb[0] as i32).abs() <= tol
            && (c.g() as i32 - rgb[1] as i32).abs() <= tol
            && (c.b() as i32 - rgb[2] as i32).abs() <= tol
    }

    #[test]
    fn renders_pdf_page_and_reports_page_count() {
        let path = std::env::temp_dir().join(format!("dtshow-{}.pdf", uuid::Uuid::new_v4()));
        std::fs::write(&path, tiny_pdf(2)).unwrap();
        let pdf = PdfFile::open(&path).unwrap();
        assert_eq!(pdf.page_count(), 2);
        assert_eq!(pdf.page_sizes(), vec![[800.0, 600.0]; 2]);
        let img = pdf.render(1, PDF_RENDER_SIDE).unwrap();
        let [w, h] = img.resolution();
        assert_eq!(
            (w, h),
            (2400, 1800),
            "trang 800×600 phóng tới cạnh dài 2400"
        );
        let px = |x: usize, y: usize| img.pixels()[y * w + x];
        assert!(close(px(5, 5), [255, 255, 255], 2), "nền trang trắng");
        let c = px(w / 2, h / 2);
        assert!(close(c, [255, 0, 0], 40), "giữa trang phải đỏ, được {c:?}");
        assert!(pdf.render(5, PDF_RENDER_SIDE).is_err());
        assert!(PdfFile::open(&fixture("green-40x30.png")).is_err());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn decodes_png_and_jpeg_and_downscales() {
        let png = decode_image(&fixture("green-40x30.png"), MAX_TEXTURE_SIDE).unwrap();
        assert_eq!(png.resolution(), [40, 30]);
        assert!(
            close(png.pixels()[0], [0, 200, 0], 3),
            "{:?}",
            png.pixels()[0]
        );

        let jpg = decode_image(&fixture("red-48x32.jpg"), 24).unwrap();
        assert_eq!(jpg.resolution(), [24, 16], "thu nhỏ theo cạnh dài");
        let c = jpg.pixels()[16 * 8 + 12];
        assert!(close(c, [200, 0, 0], 24), "{c:?}");

        assert!(decode_image(&fixture("khong-co.png"), MAX_TEXTURE_SIDE).is_err());
    }

    #[test]
    fn fit_within_keeps_aspect() {
        assert_eq!(fit_within(3840, 2160, 1920), (1920, 1080));
        assert_eq!(fit_within(100, 50, 1920), (100, 50));
        assert_eq!(fit_within(1080, 1920, 960), (540, 960));
    }

    #[test]
    fn probe_rejects_missing_files() {
        assert!(probe_media(&fixture("khong-co.mp4"), POSTER_SIDE).is_err());
    }

    /// AVFoundation reads the duration and a poster frame; other platforms do not play media.
    #[cfg(target_os = "macos")]
    #[test]
    fn probes_video_and_audio() {
        let v = probe_media(&fixture("blue-2s.mp4"), POSTER_SIDE).unwrap();
        let d = v.duration.unwrap();
        assert!((d - 2.0).abs() < 0.1, "thời lượng {d}");
        let poster = v.poster.expect("video phải có khung hình đại diện");
        assert_eq!(poster.resolution(), [160, 90]);
        let c = poster.pixels()[45 * 160 + 80];
        assert!(close(c, [0, 80, 255], 40), "khung hình xanh, được {c:?}");

        let a = probe_media(&fixture("tone-1500ms.m4a"), POSTER_SIDE).unwrap();
        assert!(a.poster.is_none());
        assert!((a.duration.unwrap() - 1.5).abs() < 0.1);
    }
}
