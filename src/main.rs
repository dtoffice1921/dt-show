//! DT Show: cross-platform event presentation (Windows, macOS, Linux).
//!
//! The operator queues images, PDFs, text, countdowns… in a playlist; the
//! audience only ever sees the live item on the second display.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod demo;
mod live;
mod media;
mod model;
mod platform;
mod remote;
mod render;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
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
        // Metal on macOS; OpenGL elsewhere keeps the Linux/Windows build light.
        #[cfg(target_os = "macos")]
        renderer: eframe::Renderer::Wgpu,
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
