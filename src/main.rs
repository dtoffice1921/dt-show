//! DT Show: event presentation for macOS (Linux and Windows build for development).
//!
//! The operator queues images, PDFs, video, music, text, countdowns… in a playlist;
//! the audience only ever sees the live item on the second display.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod capture;
mod codec;
mod convert;
mod demo;
mod dtoffice;
mod live;
mod media;
mod model;
mod platform;
mod playback;
mod remote;
mod render;
mod selftest;
mod slideshow;
mod theme;
mod update;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    init_log();
    if let Some(code) = selftest::run_if_requested() {
        std::process::exit(code);
    }
    platform::install_early();
    let open: Option<PathBuf> = platform::file_from_args();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DT Show")
            .with_app_id("dt-show")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true)
            .with_icon(app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "DT Show",
        options,
        Box::new(move |cc| Ok(Box::new(app::DtShowApp::new(cc, open)))),
    )
}

fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default()
}

/// Logs to stderr and to `platform::log_path()`. The previous run's log is kept
/// as `dt-show.old.log`, so a crash report survives one restart.
fn init_log() {
    use std::io::Write;
    struct Tee(Option<std::fs::File>);
    impl Write for Tee {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let _ = std::io::stderr().write_all(buf);
            if let Some(f) = &mut self.0 {
                let _ = f.write_all(buf);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if let Some(f) = &mut self.0 {
                let _ = f.flush();
            }
            std::io::stderr().flush()
        }
    }
    let file = platform::log_path().and_then(|path| {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::rename(&path, path.with_file_name("dt-show.old.log")).ok();
        std::fs::File::create(&path).ok()
    });
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Pipe(Box::new(Tee(file))))
        .init();
    log::info!("DT Show {} khởi động", env!("CARGO_PKG_VERSION"));
}
