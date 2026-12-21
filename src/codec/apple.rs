//! macOS decoders on the system frameworks: ImageIO, CoreGraphics and AVFoundation.

use std::ffi::c_void;
use std::path::Path;

use egui::ColorImage;
use objc2::rc::autoreleasepool;
use objc2_av_foundation::{AVAssetImageGenerator, AVMediaTypeVideo, AVURLAsset};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL, CGFloat, CGPoint,
    CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGInterpolationQuality, CGPDFBox, CGPDFDocument, CGPDFPage,
    kCGColorSpaceSRGB,
};
use objc2_core_media::CMTime;
use objc2_foundation::{NSString, NSURL};
use objc2_image_io::{
    CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
};

fn file_url(path: &Path) -> Result<CFRetained<CFURL>, String> {
    CFURL::from_file_path(path).ok_or_else(|| format!("đường dẫn không hợp lệ: {}", path.display()))
}

/// An RGBA8 premultiplied sRGB bitmap context drawing into `buf` (top row first).
fn bitmap_context(buf: &mut [u8], w: usize, h: usize) -> Result<CFRetained<CGContext>, String> {
    debug_assert_eq!(buf.len(), w * h * 4);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
        .ok_or("không tạo được không gian màu sRGB")?;
    let info = CGImageByteOrderInfo::Order32Big.0 | CGImageAlphaInfo::PremultipliedLast.0;
    // SAFETY: `buf` outlives the context (the caller drops the context first) and
    // holds exactly `h` rows of `w * 4` bytes.
    unsafe {
        CGBitmapContextCreate(
            buf.as_mut_ptr().cast::<c_void>(),
            w,
            h,
            8,
            w * 4,
            Some(&space),
            info,
        )
    }
    .ok_or_else(|| "không tạo được bộ đệm ảnh".into())
}

/// Draws a CGImage into a `w`×`h` RGBA buffer (scaling it to fill).
fn draw_cgimage(image: &CGImage, w: usize, h: usize) -> Result<ColorImage, String> {
    if w == 0 || h == 0 {
        return Err("ảnh rỗng".into());
    }
    let mut buf = vec![0u8; w * h * 4];
    {
        let ctx = bitmap_context(&mut buf, w, h)?;
        CGContext::set_interpolation_quality(Some(&ctx), CGInterpolationQuality::High);
        let rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(w as CGFloat, h as CGFloat),
        );
        CGContext::draw_image(Some(&ctx), rect, Some(image));
    }
    Ok(ColorImage::from_rgba_premultiplied([w, h], &buf))
}

/// A CGImage as RGBA, scaled down so its longest side is at most `max_side`.
pub fn scaled_cgimage(image: &CGImage, max_side: u32) -> Result<ColorImage, String> {
    let (w, h) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let longest = w.max(h).max(1) as f64;
    let k = (max_side as f64 / longest).min(1.0);
    let (w, h) = (
        ((w as f64 * k).round() as usize).max(1),
        ((h as f64 * k).round() as usize).max(1),
    );
    draw_cgimage(image, w, h)
}

pub fn decode_image(path: &Path, max_side: u32) -> Result<ColorImage, String> {
    autoreleasepool(|_| {
        let url = file_url(path)?;
        let source = unsafe { CGImageSource::with_url(&url, None) }
            .ok_or_else(|| "không đọc được tệp ảnh".to_string())?;
        // The thumbnail API decodes straight to the target size (JPEG DCT scaling, no
        // full-size bitmap) and applies the EXIF orientation.
        let max = CFNumber::new_i32(max_side as i32);
        let keys: [&CFString; 3] = unsafe {
            [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
            ]
        };
        let yes: &CFType = CFBoolean::new(true).as_ref();
        let values: [&CFType; 3] = [yes, yes, max.as_ref()];
        let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        let image = unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }
            .ok_or_else(|| "định dạng ảnh không hỗ trợ".to_string())?;
        let (w, h) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        draw_cgimage(&image, w, h)
    })
}

pub struct Pdf {
    doc: CFRetained<CGPDFDocument>,
}

impl Pdf {
    pub fn open(path: &Path) -> Result<Self, String> {
        let url = file_url(path)?;
        let doc = CGPDFDocument::with_url(Some(&url)).ok_or("PDF không hợp lệ")?;
        if CGPDFDocument::number_of_pages(Some(&doc)) == 0 {
            return Err("PDF không có trang nào".into());
        }
        Ok(Self { doc })
    }

    pub fn page_count(&self) -> usize {
        CGPDFDocument::number_of_pages(Some(&self.doc))
    }

    /// Page size in points as viewers show it (crop box, the page's own rotation applied).
    pub fn page_size(&self, page: usize) -> [f32; 2] {
        let Some(page) = CGPDFDocument::page(Some(&self.doc), page + 1) else {
            return [0.0, 0.0];
        };
        let bbox = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
        let (w, h) = (bbox.size.width as f32, bbox.size.height as f32);
        match CGPDFPage::rotation_angle(Some(&page)).rem_euclid(360) {
            90 | 270 => [h, w],
            _ => [w, h],
        }
    }

    pub fn render(&self, page: usize, longest_side: u32) -> Result<ColorImage, String> {
        autoreleasepool(|_| {
            let page: CFRetained<CGPDFPage> = CGPDFDocument::page(Some(&self.doc), page + 1)
                .ok_or_else(|| format!("không có trang {}", page + 1))?;
            let bbox = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
            let rotation = CGPDFPage::rotation_angle(Some(&page)).rem_euclid(360);
            let quarter = rotation == 90 || rotation == 270;
            let (pw, ph) = if quarter {
                (bbox.size.height, bbox.size.width)
            } else {
                (bbox.size.width, bbox.size.height)
            };
            if pw <= 0.0 || ph <= 0.0 {
                return Err("trang PDF rỗng".into());
            }
            let scale = (longest_side as CGFloat / pw.max(ph)).clamp(0.05, 8.0);
            let w = (pw * scale).round().max(1.0) as usize;
            let h = (ph * scale).round().max(1.0) as usize;
            let mut buf = vec![0u8; w * h * 4];
            {
                let ctx = bitmap_context(&mut buf, w, h)?;
                let c = Some(&*ctx);
                CGContext::set_rgb_fill_color(c, 1.0, 1.0, 1.0, 1.0);
                CGContext::fill_rect(
                    c,
                    CGRect::new(
                        CGPoint::new(0.0, 0.0),
                        CGSize::new(w as CGFloat, h as CGFloat),
                    ),
                );
                // CoreGraphics is y-up. Rotate the page the way viewers display it,
                // then map the crop box to the bitmap.
                let (wf, hf) = (w as CGFloat, h as CGFloat);
                match rotation {
                    90 => {
                        CGContext::translate_ctm(c, 0.0, hf);
                        CGContext::rotate_ctm(c, -std::f64::consts::FRAC_PI_2 as CGFloat);
                    }
                    180 => {
                        CGContext::translate_ctm(c, wf, hf);
                        CGContext::rotate_ctm(c, std::f64::consts::PI as CGFloat);
                    }
                    270 => {
                        CGContext::translate_ctm(c, wf, 0.0);
                        CGContext::rotate_ctm(c, std::f64::consts::FRAC_PI_2 as CGFloat);
                    }
                    _ => {}
                }
                CGContext::scale_ctm(c, scale, scale);
                CGContext::translate_ctm(c, -bbox.origin.x, -bbox.origin.y);
                CGContext::set_interpolation_quality(c, CGInterpolationQuality::High);
                CGContext::draw_pdf_page(c, Some(&page));
            }
            Ok(ColorImage::from_rgba_premultiplied([w, h], &buf))
        })
    }
}

fn seconds(t: CMTime) -> Option<f64> {
    let s = unsafe { t.seconds() };
    (s.is_finite() && s >= 0.0).then_some(s)
}

// The synchronous AVAsset getters are deprecated in favor of async loaders; this runs
// on the media worker thread, where blocking is the point.
#[allow(deprecated)]
pub fn probe_media(path: &Path, max_side: u32) -> Result<super::MediaProbe, String> {
    autoreleasepool(|_| unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let duration = seconds(asset.duration());
        let has_video = AVMediaTypeVideo
            .map(|video| !asset.tracksWithMediaType(video).is_empty())
            .unwrap_or(false);
        if !has_video {
            let has_audio = objc2_av_foundation::AVMediaTypeAudio
                .map(|audio| !asset.tracksWithMediaType(audio).is_empty())
                .unwrap_or(false);
            if !has_audio {
                return Err("tệp không có hình hay tiếng mà máy Mac đọc được".into());
            }
            return Ok(super::MediaProbe {
                poster: None,
                duration,
            });
        }
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        generator.setAppliesPreferredTrackTransform(true);
        let side = max_side as CGFloat;
        generator.setMaximumSize(CGSize::new(side, side));
        // A little way in: first frames are often black.
        let at = duration.map_or(0.0, |d| (d * 0.1).min(1.0));
        #[allow(deprecated)]
        let image = generator
            .copyCGImageAtTime_actualTime_error(CMTime::with_seconds(at, 600), std::ptr::null_mut())
            .map_err(|e| e.localizedDescription().to_string())?;
        let (w, h) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        Ok(super::MediaProbe {
            poster: Some(draw_cgimage(&image, w, h)?),
            duration,
        })
    })
}
