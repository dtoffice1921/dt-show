//! AVFoundation player: hardware decoding, audio output and A/V sync by the OS.
//!
//! Video frames come from an `AVPlayerItemVideoOutput` as BGRA pixel buffers. The
//! output is created once the item knows its size, asking VideoToolbox to scale to at
//! most `MAX_VIDEO_SIDE` on the GPU, so a 4K file costs no more to upload than 1080p.

use std::path::Path;

use egui::{Color32, ColorImage};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_av_foundation::{
    AVPlayer, AVPlayerActionAtItemEnd, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput,
};
use objc2_core_foundation::CFString;
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
    kCVReturnSuccess,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_quartz_core::CACurrentMediaTime;

use super::{Player, Status};

/// Longest side of decoded video frames: the audience screen's 1080p reference frame.
const MAX_VIDEO_SIDE: u32 = 1920;

pub struct AvPlayer {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    output: Option<Retained<AVPlayerItemVideoOutput>>,
    wants_video: bool,
}

/// CoreFoundation strings are toll-free bridged to `NSString`.
fn ns(key: &CFString) -> &NSString {
    // SAFETY: CFStringRef and NSString * are the same object (toll-free bridging).
    unsafe { &*(key as *const CFString).cast::<NSString>() }
}

impl AvPlayer {
    pub fn open(path: &Path, video: bool) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("trình phát phải chạy trên luồng chính")?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        // SAFETY: plain AVFoundation calls on the main thread with valid objects.
        unsafe {
            let item = AVPlayerItem::playerItemWithURL(&url, mtm);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause);
            if video {
                player.setPreventsDisplaySleepDuringVideoPlayback(true);
            }
            Ok(Self {
                player,
                item,
                output: None,
                wants_video: video,
            })
        }
    }

    /// Adds the frame output once the size is known (ready-to-play).
    fn ensure_output(&mut self) {
        if !self.wants_video || self.output.is_some() {
            return;
        }
        // SAFETY: reading item properties on the main thread.
        let (status, size) = unsafe { (self.item.status(), self.item.presentationSize()) };
        if status != AVPlayerItemStatus::ReadyToPlay {
            return;
        }
        if size.width < 1.0 || size.height < 1.0 {
            // Audio-only file used as a video item: nothing to draw.
            self.wants_video = false;
            return;
        }
        let (w, h) = crate::codec::fit_within(
            size.width.round() as u32,
            size.height.round() as u32,
            MAX_VIDEO_SIDE,
        );
        // SAFETY: the keys are CoreVideo's own constants; values are NSNumbers as documented.
        unsafe {
            let keys = [
                ns(kCVPixelBufferPixelFormatTypeKey),
                ns(kCVPixelBufferWidthKey),
                ns(kCVPixelBufferHeightKey),
            ];
            let format = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
            let width = NSNumber::new_u32(w);
            let height = NSNumber::new_u32(h);
            let values: [&AnyObject; 3] = [&format, &width, &height];
            let attrs = NSDictionary::from_slices(&keys, &values);
            let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
                AVPlayerItemVideoOutput::alloc(),
                Some(&attrs),
            );
            self.item.addOutput(&output);
            self.output = Some(output);
        }
    }
}

impl Drop for AvPlayer {
    fn drop(&mut self) {
        // Stop the sound now rather than whenever the autorelease pool drains.
        unsafe {
            self.player.pause();
            self.player.replaceCurrentItemWithPlayerItem(None);
        }
    }
}

fn seconds(t: CMTime) -> Option<f64> {
    let s = unsafe { t.seconds() };
    (s.is_finite() && s >= 0.0).then_some(s)
}

impl Player for AvPlayer {
    fn status(&self) -> Status {
        // SAFETY: property reads on the main thread.
        unsafe {
            match self.item.status() {
                AVPlayerItemStatus::ReadyToPlay => Status::Ready,
                AVPlayerItemStatus::Failed => Status::Failed(
                    self.item
                        .error()
                        .map(|e| e.localizedDescription().to_string())
                        .unwrap_or_else(|| "không phát được tệp này".into()),
                ),
                _ => Status::Loading,
            }
        }
    }

    fn play(&mut self) {
        unsafe { self.player.play() }
    }

    fn pause(&mut self) {
        unsafe { self.player.pause() }
    }

    fn position(&self) -> f64 {
        seconds(unsafe { self.player.currentTime() }).unwrap_or(0.0)
    }

    fn duration(&self) -> Option<f64> {
        seconds(unsafe { self.item.duration() }).filter(|d| *d > 0.0)
    }

    fn seek(&mut self, secs: f64) {
        // Frame-accurate: zero tolerance on both sides.
        unsafe {
            let zero = CMTime::new(0, 1);
            self.player.seekToTime_toleranceBefore_toleranceAfter(
                CMTime::with_seconds(secs, 600),
                zero,
                zero,
            );
        }
    }

    fn set_volume(&mut self, volume: f32) {
        unsafe { self.player.setVolume(volume) }
    }

    fn at_end(&self) -> bool {
        let rate = unsafe { self.player.rate() };
        match self.duration() {
            Some(d) => rate == 0.0 && self.position() >= d - 0.05,
            None => false,
        }
    }

    fn take_frame(&mut self) -> Option<ColorImage> {
        self.ensure_output();
        let output = self.output.as_ref()?;
        // SAFETY: AVPlayerItemVideoOutput is documented for use from any thread; the
        // returned buffer is owned (`copy`) and locked while it is read.
        unsafe {
            let t = output.itemTimeForHostTime(CACurrentMediaTime());
            if !output.hasNewPixelBufferForItemTime(t) {
                return None;
            }
            let buffer =
                output.copyPixelBufferForItemTime_itemTimeForDisplay(t, std::ptr::null_mut())?;
            bgra_to_image(&buffer)
        }
    }
}

/// Copies a BGRA pixel buffer into an opaque RGBA image.
unsafe fn bgra_to_image(buffer: &CVPixelBuffer) -> Option<ColorImage> {
    unsafe {
        if CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly)
            != kCVReturnSuccess
        {
            return None;
        }
        let w = CVPixelBufferGetWidth(buffer);
        let h = CVPixelBufferGetHeight(buffer);
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
        let image = (!base.is_null() && w > 0 && h > 0 && stride >= w * 4).then(|| {
            let data = std::slice::from_raw_parts(base, stride * h);
            let mut pixels = Vec::with_capacity(w * h);
            for row in data.chunks_exact(stride) {
                pixels.extend(
                    row[..w * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|&[b, g, r, _]| Color32::from_rgb(r, g, b)),
                );
            }
            ColorImage::new([w, h], pixels)
        });
        CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly);
        image
    }
}
