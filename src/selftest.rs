//! `dt-show --self-test-media FILE [FILE…]`: plays files through the real player on
//! the main thread, headless, and reports what came out. CI runs it on macOS, where
//! the AVFoundation code cannot be exercised by `cargo test` (tests do not run on
//! the main thread).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::playback::{Player, Status, system_opener};

/// Checks one file: it opens, reports a duration, plays to the end in real time and,
/// for video, delivers frames. Returns a one-line report.
fn check(path: &Path) -> Result<String, String> {
    let video = path.extension().is_some_and(|e| {
        crate::model::is_video_extension(&e.to_string_lossy().to_ascii_lowercase())
    });
    let mut player: Box<dyn Player> = system_opener()(path, video)?;
    player.set_volume(0.0);
    player.play();
    let started = Instant::now();
    let mut frames = 0usize;
    let mut last = None;
    let limit = Duration::from_secs(20);
    loop {
        crate::platform::pump_os_events(Duration::from_millis(10));
        if let Status::Failed(e) = player.status() {
            return Err(e);
        }
        if let Some(frame) = player.take_frame() {
            frames += 1;
            last = Some(frame);
        }
        if player.at_end() {
            break;
        }
        if started.elapsed() > limit {
            return Err(format!(
                "chưa phát hết sau {limit:?} (vị trí {:.2}s)",
                player.position()
            ));
        }
    }
    let duration = player.duration().ok_or("không đọc được thời lượng")?;
    let mut report = format!(
        "{}: {duration:.2}s, phát hết sau {:.2}s",
        path.display(),
        started.elapsed().as_secs_f64()
    );
    if video {
        let frame = last.ok_or("không nhận được khung hình nào")?;
        let [w, h] = frame.resolution();
        let c = frame.pixels()[(h / 2) * w + w / 2];
        report += &format!(
            ", {frames} khung {w}x{h}, điểm giữa rgb({}, {}, {})",
            c.r(),
            c.g(),
            c.b()
        );
        if frames < 10 {
            return Err(format!("quá ít khung hình: {report}"));
        }
    }
    Ok(report)
}

/// Runs the self-test if the arguments ask for it; returns the process exit code.
pub fn run_if_requested() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != "--self-test-media" {
        return None;
    }
    let mut code = 0;
    for file in args {
        match check(Path::new(&file)) {
            Ok(report) => println!("OK   {report}"),
            Err(e) => {
                println!("FAIL {}: {e}", Path::new(&file).display());
                code = 1;
            }
        }
    }
    Some(code)
}
