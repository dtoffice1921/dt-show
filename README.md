# DT Show

An event presentation app for the Mac, written in Rust. The operator queues
images, PDFs, video, music, text, countdowns and more in a playlist; the audience
screen shows only the item that is live. Other windows, notifications and the
desktop stay on the operator's laptop.

The user interface is in Vietnamese. The download is under 10 MiB: decoding is left
to macOS (AVFoundation, ImageIO, CoreGraphics). The same code builds on Linux and
Windows for development, without video and audio.

## Features

| Area             | What it does                                                                                                                         |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| Playlist         | Drag to reorder, colored named sections, per-item notes, saved as one `.dtshow` file (JSON)                                          |
| Item types       | Image, image folder slideshow, PDF (each page is a step), video, music, text, countdown, clock, whiteboard, color                    |
| Video and music  | Hardware-decoded MP4/MOV/M4V and MP3/M4A/WAV/AIFF/FLAC; seek bar, pause (`K`), loop, volume, auto-advance at end                     |
| Background music | Plays on under the following items, ducks under videos, can start before the show ("Phát nền ngay")                                  |
| Audience screen  | Separate window, borderless fullscreen on a chosen monitor; black-out key hides everything, overlays included                        |
| Transitions      | Fade, slide or cut, per item                                                                                                         |
| Drawing          | Pen, highlighter and laser pointer on the live preview, mirrored on the audience screen; zoom up to 300%                             |
| Overlays         | Corner logo, speaker lower third and scrolling announcement bar above every item                                                     |
| Timers           | Countdown items, auto-advance after N seconds, remaining time turns yellow then red                                                  |
| Phone remote     | Turn on "Từ xa", scan the QR code, control from the phone browser (no app install); Previous / Next / Black, pause video, stop music |
| Stage display    | Clock, time remaining, current and next item, notes and operator messages; in a window or any browser on the LAN                     |
| Privacy          | Nothing leaves the machine. The remote serves the local network only, is off until enabled, and needs a token                        |

Keys: `→` `Space` `PageDown` next · `←` `PageUp` previous · `B` black · `K` pause/play video · `F5` start/stop ·
`Esc` (audience window) stop · `Ctrl+S` save · `Ctrl+O` open · `Ctrl+N` new. Presentation
clickers work because they send the same keys.

Drop images, PDFs, videos, music or image folders on the window to add them after the selected item.
Dropping a `.dtshow` file opens it.

## Mac app

- Universal `DT Show.app` (Apple Silicon + Intel), macOS 11 or later, DMG under 10 MiB.
- Native menu bar in Vietnamese (DT Show, Tệp, Trình chiếu, Cửa sổ) with `⌘N` `⌘O` `⌘S`
  `⇧⌘S` and `⌥⌘P` to start/stop the show.
- `.dtshow` files have their own type and icon. Double-clicking one in Finder opens it, and
  images, PDFs, videos, music or folders can be dropped on the Dock icon.
- Quitting from the Dock, with `⌘Q` or at logout asks to save unsaved changes first.

### Build the DMG (on a Mac)

```sh
macos/build-app.sh                         # universal app + DMG in target/macos/
DT_SHOW_ARCHS=aarch64 macos/build-app.sh   # faster, Apple Silicon only
macos/size-report.sh                       # sizes per part; fails if the DMG is over 10 MiB
```

Without a signing identity the app is ad-hoc signed. On another Mac, Gatekeeper then
blocks the first launch: right-click the app, choose Open, then confirm. To ship it,
sign with a Developer ID and notarize:

```sh
DT_SHOW_SIGN_IDENTITY="Developer ID Application: <name> (<team>)" \
DT_SHOW_NOTARY_PROFILE=<notarytool keychain profile> \
macos/build-app.sh
```

The `DT Show (macOS)` GitHub Actions workflow builds the DMG on every change to the
app (or on demand) and uploads it as the `DT-Show-macOS` artifact. It also:

- checks the size budget;
- plays the test video and audio through AVFoundation (`--self-test-media`);
- smoke-tests the bundle by opening a `.dtshow` file through LaunchServices and
  quitting through an Apple Event.

The icon is drawn by `macos/make_icon.py` (Pillow), which writes `macos/AppIcon.icns`.

## Build and run from source

Requires Rust 1.95+ (egui 0.38 minimum).

```sh
cargo run --release                     # opens with a sample show
cargo run --release -- path/to/show.dtshow
cargo test
DT_SHOW_FAKE_MEDIA=1 cargo run          # Linux: fake video/audio to work on the playback UI
```

Linux needs the usual windowing libraries at runtime (`libxkbcommon-x11`, OpenGL via Mesa
or a GPU driver). Windows needs nothing extra. Contributors: see `CLAUDE.md`.

## Architecture

```
src/
  main.rs       window setup, `--self-test-media`
  model.rs      show file format, playlist navigation (pure, unit-tested)
  live.rs       runtime state: live item, transitions, timers, drawings
  render.rs     paints a 1920×1080 reference frame; shared by the audience screen and previews
  media.rs      still-media cache: worker-thread decoding, GPU textures
  codec/        images, PDF pages, video posters: macOS frameworks, or image + hayro elsewhere
  playback/     video and audio: AVFoundation player, live-item and background-music slots
  remote.rs     axum HTTP + WebSocket server for the phone remote and stage display
  app.rs        egui operator UI, audience and stage windows
  platform.rs   macOS menu bar, Finder open-document and Dock quit handling (no-ops elsewhere)
  web/          phone remote and stage display pages served by remote.rs
assets/fonts    Inter subset (SIL OFL 1.1): Latin + Vietnamese, 150 KB
macos/          Info.plist template, app icon, build-app.sh, size-report.sh
tests/fixtures  tiny media files for tests
```

- **UI:** [egui/eframe](https://github.com/emilk/egui) with the OpenGL (glow) renderer.
  Each extra window (audience, stage) is an egui viewport.
- **Video and audio:** `AVPlayer` with an `AVPlayerItemVideoOutput`. VideoToolbox decodes
  and scales frames to at most 1920 px on the GPU. One texture per video feeds the
  audience screen and every preview.
- **Images and PDF on macOS:** ImageIO (thumbnails at display size, EXIF orientation,
  HEIC) and CoreGraphics (`CGPDFDocument`). Other platforms use `image` and `hayro`.
- **macOS integration:** [muda](https://github.com/tauri-apps/muda) for the menu bar.
  Delegate methods are added to winit's `NSApplicationDelegate` class at
  will-finish-launching, so documents opened at launch are not missed.
- **Remote:** tokio + axum. Each time it is enabled it gets a fresh random token,
  which is embedded in the QR code. A WebSocket connection without the token is
  refused (401).

## Not yet implemented

- Showing another app's window (Keynote, PowerPoint): ScreenCaptureKit.
- Camera input: AVCaptureSession.
- Listing monitors by name in the audience-screen picker. egui does not expose the
  monitor list yet, so it picks by index.
- Video and audio on Linux and Windows (development builds only show a notice).
