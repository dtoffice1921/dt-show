# DT Show

[![CI](https://github.com/dtoffice1921/dt-show/actions/workflows/ci.yml/badge.svg)](https://github.com/dtoffice1921/dt-show/actions/workflows/ci.yml)
[![macOS](https://github.com/dtoffice1921/dt-show/actions/workflows/macos.yml/badge.svg)](https://github.com/dtoffice1921/dt-show/actions/workflows/macos.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Ứng dụng trình chiếu sự kiện cho Mac, viết bằng Rust.** Người điều khiển xếp ảnh,
PDF, PowerPoint, Word, Excel, Keynote, video, nhạc, chữ, đồng hồ đếm ngược… vào một
danh sách phát; màn hình khán giả
(máy chiếu, TV, LED) chỉ hiện đúng mục đang phát. Cửa sổ khác, thông báo và màn hình
nền vẫn ở lại trên laptop của người điều khiển.

- Danh sách phát kéo thả, chia mục theo màu, ghi chú cho từng mục.
- Mở được PowerPoint, Word, Excel, Keynote, Pages, Numbers, OpenDocument: tự chuyển
  sang PDF bằng ứng dụng có sẵn trên máy: **DT Office** trước tiên (chạy ngầm, không
  hỏi quyền), rồi Microsoft PowerPoint/Word/Excel, Keynote/Pages/Numbers hoặc
  LibreOffice. Nút **✎ Sửa trong DT Office** mở tệp ra sửa.
- Trang A4 dọc chiếu vừa chiều ngang màn hình, cuộn từng đoạn; có xoay trang 90°.
- Phóng to nội dung bằng trackpad (chụm hai ngón), phím `+` `-` `0`, hoặc chụm ngón
  trên màn hình xem trước của điện thoại.
- Chiếu **một hay nhiều cửa sổ đang mở** (trình duyệt, bảng tính, Zoom…) lên màn hình
  khán giả, xếp cạnh nhau, hình cập nhật trực tiếp.
- Giao diện sáng nhiều màu (hoặc tối cho phòng tối), mỗi loại mục một màu.
- Gắn nhạc nền vào bất kỳ mục nào (nút **♪ Nhạc kèm**), hoặc phát nhạc ngay từ menu **♪ Nhạc**.
- Video và nhạc giải mã bằng phần cứng của macOS; nhạc nền tự giảm âm lượng khi phát video.
- Điều khiển từ điện thoại qua mã QR (chỉ trong mạng nội bộ, có mã bảo vệ), không cần cài app.
- Màn hình sân khấu cho diễn giả: giờ, thời gian còn lại, mục kế tiếp, ghi chú.
- Bút vẽ, bút dạ quang, con trỏ laser; logo góc, tên diễn giả, dòng chữ chạy.
- Gọn nhẹ: bản cài đặt DMG khoảng 6 MB, chạy được trên cả Apple Silicon và Intel
  (macOS 11 trở lên).

Giao diện tiếng Việt. Không gửi dữ liệu ra ngoài máy (chỉ kết nối GitHub khi bạn bấm Kiểm tra cập nhật).

## Tải về

- **Bản phát hành:** trang [Releases](https://github.com/dtoffice1921/dt-show/releases)
  (tệp `DT-Show-<phiên bản>.dmg`).
- **Bản mới nhất từ mã nguồn:** mở lần chạy gần nhất của workflow
  [macOS](https://github.com/dtoffice1921/dt-show/actions/workflows/macos.yml)
  và tải artifact `DT-Show-macOS` (cần đăng nhập GitHub).

Từ bản 0.2.0, **Tệp › Kiểm tra cập nhật…** (hoặc menu **DT Show › Kiểm tra cập nhật…**) tải
và cài bản mới nhất, rồi khởi động lại; ứng dụng chỉ kết nối GitHub khi bạn bấm.

Mở DMG, kéo **DT Show** vào **Applications**. Bản dựng chưa được Apple công chứng
(notarize), nên lần mở đầu tiên: nhấp chuột phải vào ứng dụng → **Mở** (Open) → **Mở**.

## About (English)

An event presentation app for the Mac, written in Rust. The operator queues
images, PDFs, PowerPoint, Word, Excel and Keynote files, video, music, text,
countdowns and more in a playlist; the audience
screen shows only the item that is live. Other windows, notifications and the
desktop stay on the operator's laptop.

The user interface is in Vietnamese. The download is under 10 MiB: decoding is left
to macOS (AVFoundation, ImageIO, CoreGraphics). The same code builds on Linux and
Windows for development, without video and audio.

## Features

| Area             | What it does                                                                                                                                                 |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Playlist         | Drag to reorder, colored named sections, per-item notes, saved as one `.dtshow` file (JSON)                                                                  |
| Item types       | Image, image folder slideshow, PDF (each page is a step), video, music, text, countdown, clock, whiteboard, color, open windows                              |
| Open windows     | Pick one or more windows of other apps; they show live on the audience screen, side by side, even when covered (needs Screen Recording access)               |
| Look             | Light pastel board look by default, each item kind in its own color; dark look in Tệp › Giao diện tối, remembered                                            |
| Documents        | PowerPoint, Word, Excel, Keynote, Pages, Numbers, OpenDocument, RTF: converted to PDF once, cached, then shown like a PDF                                    |
| Page views       | Whole page, top/bottom halves, or fit width (a portrait A4 page becomes 3 overlapping 16:9 bands); rotate 90°/180°/270°                                      |
| Zoom             | Trackpad pinch or `⌘`-scroll, two-finger scroll or drag to pan, double-click / `0` to reset, up to 400%; also from the phone                                 |
| Video and music  | Hardware-decoded MP4/MOV/M4V and MP3/M4A/WAV/AIFF/FLAC; seek bar, pause (`K`), loop, volume, auto-advance at end                                             |
| Background music | Plays on under the following items, ducks under videos, can start before the show ("Phát nền ngay")                                                          |
| Attached music   | Any slide, image or document can carry its own music file ("♪ Nhạc kèm"): volume, loop, keep playing after the item or stop                                  |
| Audience screen  | Asked at each start ("Chiếu ra đâu?"): extended display, full screen here, or an app window; switch live; black-out hides everything                         |
| Transitions      | Fade, slide or cut, per item                                                                                                                                 |
| Drawing          | Pen, highlighter and laser pointer on the live preview, mirrored on the audience screen                                                                      |
| Overlays         | Corner logo, speaker lower third and scrolling announcement bar above every item                                                                             |
| Timers           | Countdown items, auto-advance after N seconds, remaining time turns yellow then red                                                                          |
| Phone remote     | Turn on "Từ xa", scan the QR code, control from the phone browser (no app install); live preview with pinch zoom, Previous / Next / Black, pause, stop music |
| Stage display    | Clock, time remaining, current and next item, notes and operator messages; in a window or any browser on the LAN                                             |
| Updates          | Tệp › Kiểm tra cập nhật…: downloads the newest release, checks its SHA-256, replaces the app and relaunches it                                               |
| Privacy          | Nothing leaves the machine except the update check you start. The remote serves the local network only, is off until enabled, and needs a token              |

Keys: `→` `Space` `PageDown` next · `←` `PageUp` previous · `B` black · `K` pause/play video · `+` `-` `0` zoom · `F5` start/stop ·
`Esc` (audience window) stop · `Ctrl+S` save · `Ctrl+O` open · `Ctrl+N` new. Presentation
clickers work because they send the same keys.

Drop images, PDFs, Office or iWork documents, videos, music or image folders on the window to add
them after the selected item. Dropping a `.dtshow` file opens it.

### Documents (PowerPoint, Word, Excel, Keynote…)

DT Show does not carry an Office engine (it would not fit in 10 MiB). It asks an app already on
the Mac to export a PDF, once, and caches it in `~/Library/Caches/DT Show/documents`:

1. **DT Office**, the sister office suite, when installed: it converts PowerPoint, Word and Excel
   files (also `.ppt` `.doc` `.odp` `.odt` `.ods` `.csv` `.md` `.html`) in the background, with no
   window and no permission prompt.
2. **Microsoft PowerPoint, Word or Excel**, or **Keynote, Pages or Numbers** (free from the App
   Store), whichever is installed, wherever it is installed. The Mac's default app for the file
   (Finder › Get Info › Open with) is tried first. The first time, macOS asks whether DT Show may
   control the app: choose **OK**. If you chose "Don't Allow", turn it back on in System Settings ›
   Privacy & Security › Automation.
3. **LibreOffice** (free) if those are missing or cannot open the file, which is usually the case
   for OpenDocument (`.odp` `.odt` `.ods`).

**Slide decks keep their animations and videos**: with "Chiếu bằng DT Office/PowerPoint/Keynote" on
(the default for `.pptx` `.ppt` `.key` `.odp` when one of them is installed), DT Show has the app
play the deck itself when it goes live:

- The app shows the deck with every animation, transition, video and sound, where DT Show's output
  goes: full screen on the chosen screen, or, with "Cửa sổ ứng dụng", PowerPoint plays in a window
  where DT Show's audience window was. DT Show's audience window steps aside and comes back on top
  for black-out (`B`). On an extended display DT Show takes the front again on the Mac, so the
  playlist and the keys stay with the operator.
- Next and Previous in DT Show, a clicker and the phone remote drive the app. The live preview, the
  phone and the stage display follow the slide shown.
- After the last slide the playlist moves on by itself. If the app stops early (`Esc` in the app),
  DT Show shows the still slide instead.
- "Chiếu bằng" picks the app per item. The default ("Tự chọn") is **DT Office** when installed
  (`.pptx` `.odp`), then the Mac's default app for the file, then PowerPoint, then Keynote. DT Office
  plays in a window or full screen on any screen, opens in the background without taking the front,
  needs no permission prompt and leaves nothing open. In DT Office, Trình chiếu › **Chiếu bằng DT
  Show** saves the deck and adds it to DT Show. For PowerPoint and Keynote: the first time, macOS asks whether DT Show may control it (choose
  **OK**), and PowerPoint may ask to grant access to the folder.
- Keynote's scripting cannot choose a screen or play in a window: it plays full screen where its own
  settings say (Play › Swap Displays). With "Cửa sổ ứng dụng" a Keynote deck is shown as stills.
  Click DT Show in the Dock to return to the playlist.

Turn the option off for a still-image show with DT Show's logo, lower third and ticker on top.
Text documents and spreadsheets are always shown as pages.

MKV, AVI, WebM and WMV videos are not supported by macOS; convert them to MP4 (for example with
HandBrake).

### Where the show goes

Pressing **▶ Bắt đầu chiếu** (`F5`), **▶ Chiếu mục này** or double-clicking an item asks
**"Chiếu ra đâu?"**, like the Mac's own screen mirroring menu (`Enter` takes the highlighted
choice, `1` `2` `3` pick one, `Esc` cancels):

1. **Màn hình mở rộng: _TV name_**: the audience sees only the show on the TV or projector; the
   Mac keeps the playlist, notes and next item. Use this for events. The display must be set to
   **Extend**, not Mirror, in System Settings › Displays.
2. **Toàn màn hình**: covers the Mac's own screen. Use it when the Mac mirrors to the TV or there
   is only one screen. Control with the arrow keys, a clicker or the phone; `Esc` ends the show.
3. **Cửa sổ ứng dụng**: a normal window to rehearse in, or to share in Zoom, Meet or OBS.

"Chiếu ra" in the top bar shows the choice and changes it during the show. On a screen the
audience window is a borderless window above the menu bar, not a macOS full-screen Space, so the
operator window stays on the Mac and clicking the Dock icon brings it to the front.

### Where the sound comes from

Video and music play through the Mac's selected sound output: the built-in speakers, or the
projector/TV when it is connected by HDMI. Choose it in System Settings › Sound › Output (the
**♪ Nhạc** menu has a shortcut).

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

The `macOS` GitHub Actions workflow builds the DMG on every push to `main`
(or on demand) and uploads it as the `DT-Show-macOS` artifact. Pushing a tag such as
`v0.1.0`, or publishing a release with a new `v*` tag on GitHub's website, attaches
the DMG to that GitHub Release. The workflow also:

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
  media.rs      still-media cache: worker-thread decoding, document conversion, GPU textures
  convert.rs    Office/iWork documents to PDF via DT Office, Office, iWork or LibreOffice
  dtoffice.rs   DT Office's genoffice CLI: headless conversion, "Sửa trong DT Office"
  slideshow.rs  has PowerPoint or Keynote play a deck (AppleScript), follows its slide
  update.rs     "Kiểm tra cập nhật": newest GitHub release, verified DMG, replaces the app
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
- Video and audio on Linux and Windows (development builds only show a notice).

## License

- DT Show's source code is released under the [MIT License](LICENSE),
  © 2026 DT Office.
- The bundled font is a subset of [Inter](https://github.com/rsms/inter) by The
  Inter Project Authors, under the [SIL Open Font License 1.1](assets/fonts/OFL.txt).
- The app uses open-source Rust crates under permissive licenses (MIT, Apache-2.0,
  BSD, ISC, Zlib, Unicode-3.0). Their notices are collected in
  [THIRD-PARTY-LICENSES.html](THIRD-PARTY-LICENSES.html), which ships inside the app
  (menu **DT Show › Giấy phép mã nguồn mở…**). After changing dependencies,
  regenerate it with [cargo-about](https://github.com/EmbarkStudios/cargo-about):

  ```sh
  cargo install cargo-about --version 0.9.3 --locked --features cli
  cargo about generate -o THIRD-PARTY-LICENSES.html about.hbs
  ```

- macOS frameworks (AVFoundation, ImageIO, CoreGraphics…) are part of the operating
  system and are not redistributed.

Contributions are accepted under the same MIT License.
