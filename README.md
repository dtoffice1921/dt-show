# DT Show

A cross-platform event presentation app written in Rust. The operator queues
images, PDFs, text, countdowns and more in a playlist; the audience screen shows
only the item that is live. Other windows, notifications and the desktop stay
on the operator's laptop.

The user interface is in Vietnamese.

## Features

| Area            | What it does                                                                                                     |
| --------------- | ---------------------------------------------------------------------------------------------------------------- |
| Playlist        | Drag to reorder, colored named sections, per-item notes, saved as one `.dtshow` file (JSON)                      |
| Item types      | Image, image folder slideshow, PDF (each page is a step), text, countdown, clock, whiteboard, solid color        |
| Audience screen | Separate window, borderless fullscreen on a chosen monitor; black-out key hides everything, overlays included    |
| Transitions     | Fade, slide or cut, per item                                                                                     |
| Drawing         | Pen, highlighter and laser pointer on the live preview, mirrored on the audience screen; zoom up to 300%         |
| Overlays        | Corner logo, speaker lower third and scrolling announcement bar above every item                                 |
| Timers          | Countdown items, auto-advance after N seconds, remaining time turns yellow then red                              |
| Phone remote    | Turn on "Từ xa", scan the QR code, control from the phone browser (no app install); Previous / Next / Black      |
| Stage display   | Clock, time remaining, current and next item, notes and operator messages; in a window or any browser on the LAN |
| Privacy         | Nothing leaves the machine. The remote serves the local network only, is off until enabled, and needs a token    |

Keys: `→` `Space` `PageDown` next · `←` `PageUp` previous · `B` black · `F5` start/stop ·
`Esc` (audience window) stop · `Ctrl+S` save · `Ctrl+O` open · `Ctrl+N` new. Presentation
clickers work because they send the same keys.

Drop images, PDFs or image folders on the window to add them after the selected item.
Dropping a `.dtshow` file opens it.

## Build and run

Requires Rust 1.95+ (egui 0.38 minimum).

```sh
cd rust/dt-show
cargo run --release                     # opens with a sample show
cargo run --release -- path/to/show.dtshow
cargo test
```

Linux needs the usual windowing libraries at runtime (`libxkbcommon-x11`, OpenGL via Mesa
or a GPU driver). Windows and macOS need nothing extra.

## Architecture

```
src/
  main.rs     window setup
  model.rs    show file format, playlist navigation (pure, unit-tested)
  live.rs     runtime state: live item, transitions, timers, drawings
  render.rs   paints a 1920×1080 reference frame; shared by the audience screen and previews
  media.rs    background image decoding and PDF rasterization (hayro, pure Rust)
  remote.rs   axum HTTP + WebSocket server for the phone remote and stage display
  app.rs      egui operator UI, audience and stage windows
  web/        phone remote and stage display pages served by remote.rs
assets/fonts  Inter (SIL OFL 1.1), embedded so Vietnamese renders the same on every machine
```

- UI: [egui/eframe](https://github.com/emilk/egui) (OpenGL via glow). Each extra
  window (audience, stage) is an egui viewport.
- PDF: [hayro](https://github.com/LaurenzV/hayro), so there is no native PDFium
  dependency to ship.
- Remote: tokio + axum. Each time it is enabled it gets a fresh random token, which
  is embedded in the QR code. A WebSocket connection without the token is refused (401).

## Not yet implemented

These features need platform-specific capture or decoding work and are left for later:

- Video and audio items, including background music (needs FFmpeg/GStreamer, or rodio
  for audio)
- Showing another app's window (Keynote, PowerPoint): needs per-OS screen capture
  (ScreenCaptureKit, Windows.Graphics.Capture, PipeWire)
- Camera input
- Listing monitors by name in the audience-screen picker (egui does not expose
  the monitor list yet, so it picks by index)
