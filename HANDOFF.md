# DT Show: handoff

State of the project for whoever picks it up next (person or agent). Read
`CLAUDE.md` for the rules and commands, and `README.md` for the feature list.

_Last updated: 2026-12-21 (0.6.1 released)._

## What exists

A Mac presentation app in Rust (egui/eframe) for event operators:

- a playlist of items;
- an audience screen that shows only the live item;
- an operator view with live and next previews;
- a phone remote (QR code, LAN only, token-gated);
- a stage display.

The UI is in Vietnamese.

| Area                                                                                                | Status                  |
| --------------------------------------------------------------------------------------------------- | ----------------------- |
| Playlist, sections, notes, `.dtshow` save/open (relative media paths)                               | Done                    |
| Image, image folder slideshow, PDF (page per step), text, countdown, clock, whiteboard, solid color | Done                    |
| **Video** (MP4/MOV/M4V) and **audio** (MP3/M4A/AAC/WAV/AIFF/CAF/FLAC)                               | Done, macOS only        |
| Background music across items, ducking under video, "Phát nền ngay" before the show                 | Done                    |
| Music attached to any item ("♪ Nhạc kèm"), top-bar "♪ Nhạc" menu, sound output shortcut             | Done                    |
| Office/iWork/OpenDocument files → PDF via MS Office, iWork or LibreOffice, cached                   | Done, Mac apps untested |
| PDF page views (whole, halves, fit width) and rotation                                              | Done                    |
| Zoom to 400%: pinch, ⌘-scroll, keys, toolbar, phone preview pinch/drag                              | Done                    |
| Transport: pause/play (`K`), seek bar, loop, volume, auto-advance at end                            | Done                    |
| Transitions (fade/slide/cut), black-out, drawing (pen/highlighter/laser)                            | Done                    |
| Overlays: logo, lower third, ticker                                                                 | Done                    |
| Phone remote: live preview, zoom, next/prev/black, pause video, stop music; stage display           | Done                    |
| Mac app: universal `.app`, DMG, Vietnamese menu bar, Finder/Dock open, quit-with-unsaved prompt     | Done                    |
| Size: DMG budget 10 MiB enforced in CI                                                              | Done, see numbers below |
| **Open windows** item: one or more windows of other apps, live, side by side (`capture.rs`)         | Done, Mac untested      |
| Light pastel look (default) and dark look, item-kind colors, cards (`theme.rs`)                     | Done                    |
| Camera, monitor names                                                                               | Not started             |

## Audience output

Starting a show (`F5`, "Bắt đầu chiếu", "Chiếu mục này", double-click) opens the
"Chiếu ra đâu?" chooser (`App::output_chooser`): each extended display by name, full
screen on the operator's display, or an app window. `Output::Screen(id)` uses the
macOS `CGDirectDisplayID` from `NSScreen`.

On macOS a covered screen is **not** a native full-screen Space. The first build used
egui's `with_fullscreen`, which winit turns into `toggleFullScreen`. On a real Mac
with an extended display, the operator window then disappeared and the Dock did not
bring it back; only the arrow keys still worked. Now the audience viewport is a
borderless window that `platform::cover_display` puts at `NSStatusWindowLevel` over
the screen's frame. On the main screen it also hides the menu bar and Dock
(presentation options), and `uncover` restores them when the show stops. The Dock
reopen handler fronts the operator window. Other platforms keep egui's borderless
full screen by monitor index.

## Updates

`update.rs`, opened from Tệp › Kiểm tra cập nhật… or DT Show › Kiểm tra cập nhật…:

1. `GET https://api.github.com/repos/dtoffice1921/dt-show/releases/latest` through
   `/usr/bin/curl` (no TLS crate in the app). A 404 means no release yet. The tag is
   compared numerically with `CARGO_PKG_VERSION`.
2. "Cập nhật ngay" downloads the `.dmg` asset into the temp folder (progress from
   the file size), fetches the `.sha256` asset and compares it with `shasum -a 256`.
   Only `https://github.com/` and `https://api.github.com/` URLs are accepted, and
   redirects must stay on HTTPS.
3. `hdiutil attach` the DMG, check the new app's `CFBundleIdentifier` matches the
   running one, `ditto` it next to the running bundle, swap by rename (the old one
   is restored if the second rename fails), detach.
4. "Khởi động lại" (disabled while presenting) starts a shell that waits for this
   process to exit and then `open`s the app, and goes through the normal quit
   path, so unsaved changes are asked about first.

When the app cannot replace itself (run from the DMG or App Translocation, a
folder it cannot write, a development build), it opens the DMG or the release
page instead. Linux builds only open the release page. Nothing runs unless the
operator asks.

## Documents, page views and zoom

- **Conversion** (`convert.rs`): `Item::from_path` turns any Office/iWork/OpenDocument
  file into a PDF item. The media cache's conversion thread calls `convert::to_pdf`,
  which tries **DT Office** first (`dtoffice.rs`, below), then the installed Mac
  apps for the kind (`mac_apps`: PowerPoint/Keynote,
  Word/Pages, Excel/Numbers; the Mac's default app for the file first), then
  LibreOffice. Apps are found by bundle id through LaunchServices, else by name in
  /Applications, /System/Applications, ~/Applications and `fullPathForApplication`
  (`platform::app_installed`, `platform::is_default_app`, cached 5 s): the owner's
  Keynote was not found by id. Scripts address apps by name. `mac_export` first has
  the app write straight into DT Show's cache folder (iWork: file reference in the
  event; Office: a one-time "Grant Access" prompt; Office gets an HFS path string),
  then falls back to the app's sandbox container and a copy. On the owner's Mac
  (0.3.0) that copy failed with EPERM: macOS protects other apps' containers. The
  script closes only a document it opened itself. The PDF ends in
  `~/Library/Caches/DT Show/documents` (`DT_SHOW_CACHE_DIR` overrides it). Error
  -1743 means the user refused the Automation prompt (`NSAppleEventsUsageDescription`
  in `Info.plist`). Timeout 300 s. The PDF has no animations or media; decks keep
  them by playing in the app (below).
- **DT Office** (`dtoffice.rs`): the owner's own office suite (Electron, bundle id
  `com.genoffice.app`, bundle name "DT Office", earlier "GenOffice"; source in the
  private `dtoffice1921/dt-office-private`). Its bundled CLI
  `Contents/Resources/cli/genoffice` runs `convert <file> --to pdf --out <path>
--force --json` headless: no window, no AppleScript, no sandbox, no prompts. Formats
  it only imports take two steps (`steps()`: ppt/odp → pptx, doc/odt → docx, ods →
  xlsx, then pdf); the file in between is deleted. Errors come back as JSON on stdout
  (`{status, message, suggestion?}`, `convert::wait` reads them through
  `dtoffice::json_error`). `cli()` order: `DT_SHOW_GENOFFICE` (dev), the installed
  app, `genoffice` in /usr/local/bin, /opt/homebrew/bin or PATH. The inspector's
  "✎ Sửa trong DT Office" runs `open -a <DT Office.app> <file>`; ⟳ reloads after a
  save.
- **DT Office as a deck player** (`dtoffice::ShowLink`, `slideshow::Apps`):
  `App::DtOffice` / `DeckPlayer::DtOffice` ("Chiếu bằng: DT Office"), first in
  `Auto` for `.pptx`/`.odp` when `dtoffice::can_present()`: the installed DT Office's
  `Contents/Resources/cli/package.json` version is 0.11.0 or newer (older DT Office
  has no `present`; decks then go to PowerPoint/Keynote). No AppleScript: the
  worker's scripts map to DT Office's control socket (protocol 2, DT Office's
  `packages/cli/src/control-protocol.ts`). `control.json` (endpoint + per-run token)
  is in DT Office's userData under `~/Library/Application Support/`: DT Office
  keeps the first of `DTOffice`, `DT Office`, `GenOffice`, `AI Office` (dev:
  `DTOffice-Dev`, `GenOffice-Dev`, `GenOffice Dev`, `DT Office-Dev`) that has data,
  so `dtoffice::PROFILES` tries them all and uses the first with a live socket.
  0.5.0 knew only `GenOffice*`: with DT Office 1.1.2 ("DTOffice") it launched DT
  Office and waited 40 s for nothing, and the owner saw a deck stuck on slide 1.
  `DT_SHOW_DTOFFICE_CONTROL=<control.json>` points
  at a dev build on any OS. Open remembers the path; Run sends `present {path,
slide (0-based), placement {mode window|screen, x, y, width, height}}` (Run's args
  now carry the placement after name and slide for every app; the AppleScripts
  ignore extra args); Next/Prev/Stop send `show {action}`; Poll sends `show state`
  → `playing N` / `done` (DT Office's end screen) / `stopped`. Only `present` may
  launch DT Office (`open -g -a`, background) and waits up to 40 s for its socket; a
  poll with DT Office gone reads `stopped`. An empty reply means a DT Office without
  `present`: the error asks to update DT Office. DT Office's side: `present` opens
  the deck in a tab if needed (without raising DT Office), waits for the editor,
  then opens a `?mode=show` window (its own `SlideShowView`, transitions,
  animations, media) placed by its main process: a borderless window at the rect,
  or over the whole display holding it at the `status` level; shown inactive so DT
  Show keeps the keys. Stop closes that window; DT Office keeps the tab. DT
  Office's ribbon (Trình chiếu › Chiếu bằng DT Show, macOS) saves and runs `open -b
com.dtoffice.dtshow <file>`.
- **Decks in PowerPoint/Keynote** (`slideshow.rs`, `App::sync_slideshow`): a live
  `Pdf` item with `play_in_app` (default on) whose file `slideshow::app_for(path,
player)` maps to an installed app is played by that app. `player` (`DeckPlayer`,
  "Chiếu bằng" in the inspector) is `Auto` (DT Office, then the Mac's default app
  for the file, then PowerPoint, then Keynote), `DtOffice`, `PowerPoint` or `Keynote`. `App::deck_placement` passes
  where to play: `Placement::Window(rect)` (the audience window's last outer rect,
  `audience_rect`) in "Cửa sổ ứng dụng" mode, `Placement::Screen(rect)` otherwise.
  A start is several scripts (`start_deck`): `Open` (answers the document's name,
  whether DT Show opened it and launched the app), PowerPoint's optional `Prepare`
  (moves the deck's window to the target screen, whose screen the full-screen show
  opens on, and sets the show type), `Run`, and in window mode the optional
  `Place` (sizes the show window). AppleScript compiles a whole script first and an
  unknown term is a compile error `try` cannot catch: 0.3.0 put the new terms into
  the start script and PowerPoint stopped playing on the owner's Mac. Optional
  scripts only log. `Stop` ends the show; `Close` closes the document DT Show
  opened and quits an app DT Show launched; both run when the show ends, on Esc in
  the app, after a failed start, on a new start and on quit
  (`Slideshow::shutdown` from `on_exit`). Keynote makes a new document every time
  it opens a PowerPoint file, which left the owner with many Keynote windows. Keynote's
  scripting has neither, so a Keynote deck in window mode is shown as stills with a
  one-time toast (`window_notice`). Once PowerPoint plays on a screen other than the
  operator's, DT Show activates itself once (`InApp::refocused`). A failure is
  kept in `deck_error` and shown in the inspector.
- **Log** (`main::init_log`, `platform::log_path`): stderr plus
  `~/Library/Logs/DT Show/dt-show.log` (previous run in `dt-show.old.log`). Tệp ›
  Mở nhật ký… reveals it in Finder. Ask the owner for it when a Mac-only path
  fails: deck starts, failures and conversion errors are logged. A worker thread runs AppleScripts through
  `osascript`: start at a slide, next, previous, stop, and a poll every 350 ms
  (`playing N` / `stopped` / `done`). The poll sets the live step, so previews, the
  phone and the stage display follow. The audience window is not drawn while the app
  plays (`App::app_on_screen`) and comes back for black-out. At the last slide an end
  moves the playlist on; an early end or a failure leaves the still PDF and a toast,
  and `in_app_off` keeps the item from restarting until it is taken again.
  `DT_SHOW_FAKE_SLIDESHOW=<slides>` fakes the app on Linux.
- **Page views** (`model::page_cuts`): `Page`, `Halves`, `Width`. Width cuts a page into
  evenly spaced, overlapping 16:9 bands; each band is one Next step. Rotation is
  applied to the page size first, so a rotated landscape page gets fewer bands.
  Documents of the text kind default to `Width`.
- **Zoom** (`live.rs`): `zoom` 1–4 and `zoom_focus`; `content_min` keeps the frame
  covered. Gestures in `App::zoom_gestures` serve the live preview and the audience
  window. Hi-res PDF pages (4096 px) render when the page is shown larger than the
  2400 px render.
- **Phone preview** (`remote.rs`, `web/remote.html`): clients with `preview=1` get
  384×216 RGB binary frames, cut from a screenshot of the main window's live preview
  when the picture changes (at most every 150 ms) or once a second. Identical frames
  are not resent. Pinch, drag and double-tap send `zoom`, `pan`, `zoom_reset`.
- **Attached music** (`Item.music`): plays in the `music` slot like background music;
  with `keep_playing` off it stops when the show leaves the item.

## How video and audio work

`src/playback/mod.rs` has two slots:

- **`main`**: the live item's video, or audio that is not background music.
  - Opens when the item goes live; a new take (going away and coming back) restarts
    it from the start.
  - Pauses during black-out.
  - When the show moves on, the picture freezes on its last frame for the
    transition and the sound fades out over 0.6 s.
- **`music`**: an audio item with "Nhạc nền" on.
  - Starts once per take of its item and keeps playing under later items.
  - Ducks to silence while `main` plays audibly.
  - Stops on "■ Tắt", on deleting its item, or when another background track
    starts (cross-fade).
  - "Phát nền ngay" starts it without going live (walk-in music before the show).

On macOS `avf.rs` wraps `AVPlayer` with an `AVPlayerItemVideoOutput`, added once the
item knows its size, with VideoToolbox scaling to at most 1920 px. Each repaint
pulls the newest BGRA frame and uploads it to one texture; the audience window and
every preview draw that texture. Posters and durations for previews come from
`AVAssetImageGenerator` on the media worker (`codec/apple.rs`).

Linux and Windows builds have no video or audio. `DT_SHOW_FAKE_MEDIA=1` swaps in a
synthetic 12-second player so the playback UI can be developed and screenshotted
there.

## Open windows ("Cửa sổ đang mở", 0.6.0)

- **Item**: `ItemKind::Windows { windows: Vec<WindowRef>, fit, background }`. A
  `WindowRef` keeps the app name, the window title and the window number when it
  was picked. Window numbers change when an app restarts, so `capture::resolve`
  takes the same number if that window still belongs to the app, else the app's
  window with the same title, else its first window.
- **Picking**: "＋ Cửa sổ…" in the playlist card (and "＋ Chọn cửa sổ…" in the
  inspector of such an item) opens `window_picker_ui`: other apps' on-screen
  windows (`CGWindowListCopyWindowInfo`, layer 0, not DT Show's, not under 120×80)
  with live thumbnails, ticked in order. Several make one item tiled in a grid
  (`capture::grid`: 2 side by side, 3–4 in 2×2, last row centered), or one item
  each ("Thêm … mục riêng").
- **Capture**: `capture::Capturer` (owned by `Media`) runs a thread. The renderer
  asks for each window it paints (`texture(r, live)`): ~15 fps for the audience
  window, 2 fps for previews; a window not painted for 3 s is dropped. Frames come
  from `CGWindowListCreateImage(…, OptionIncludingWindow, id, BoundsIgnoreFraming |
NominalResolution)`, scaled to 2560 px at most, which captures the window's own
  pixels even when DT Show's audience window covers it. It is deprecated in favor
  of ScreenCaptureKit but still works on macOS 11–26 and keeps the macOS 11 floor;
  move to `SCStream` if Apple removes it.
- **Permission**: Screen Recording. Without it the list has no titles and frames
  are empty: the picker shows a warning with "Cấp quyền Ghi màn hình…"
  (`CGRequestScreenCaptureAccess`), the operator preview says so, the audience sees
  only the background. macOS applies the permission after DT Show restarts.
- **Linux**: `DT_SHOW_FAKE_MEDIA=1` lists three pretend windows with moving
  pictures.

## Look (0.6.0)

`theme.rs` holds two palettes: a light "pastel board" one (default: lavender
background, white rounded cards with soft shadows, blue primary buttons) and a
navy dark one (Tệp › Giao diện tối, kept in eframe storage under `dark_ui`).
Every operator color comes from `theme::p()`. Item kinds have their own colors
(`theme::kind_color`): the playlist paints each item as a card with that color's
disc, a pastel fill when selected, a red outline while live, and sections as
colored headers like a board's columns. The audience picture, the previews and
the stage display keep their own colors in both looks.

## Verification status

| Check                                                                                                                            | Where                                   | Result                                                               |
| -------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------- | -------------------------------------------------------------------- |
| 47 unit tests (model, live, render, codec, convert, dtoffice, slideshow, update, …)                                              | Linux                                   | Pass                                                                 |
| DT Office route: two-step ppt → pptx → pdf, JSON error, the file in between removed                                              | Linux, fake `genoffice`                 | Pass                                                                 |
| Real DT Office `genoffice` (dev build, Xvfb): pptx → pdf 5 pages 2.1 s; odt → docx → pdf                                         | Linux, `real_genoffice`                 | Pass                                                                 |
| Real DT Office show via the worker: start at slide 2, Next, Prev, past the end → Ended                                           | Linux, Xvfb, `real_dt_office_show`      | Pass, 2.7 s                                                          |
| 0.6.0: DT Office 1.1.2 (merge branch) plays a 57-slide deck from /tmp: 2 Next while opening, every slide to 57, Prev, end        | Linux, Xvfb, `real_dt_office_long_deck` | Pass, 5.1 s (first run found DT Office's temp-file bug, fixed there) |
| 0.6.1: export scripts for PowerPoint, Keynote, Word, Pages, Excel, Numbers compile (`export_scripts_compile`)                    | Owner's Mac, `osacompile`               | Pass; the exports themselves were not run                            |
| 0.6.0: released DT Office 1.1.2 plays a 57-slide deck from /private/tmp and from Downloads, `control.json` found in `DT Office/` | Owner's Mac, `real_dt_office_long_deck` | Pass, 5.0 s and 4.8 s                                                |
| 0.6.0: 56 unit tests incl. window resolve/grid, steps queued during a slow start, DT Office profile names                        | Linux                                   | Pass                                                                 |
| 0.6.0: light and dark looks, window picker, 3 fake windows tiled on the audience window                                          | Linux, Xvfb screenshots                 | Looks right                                                          |
| DT Office `present`/`show` over its socket: window at the rect, full screen, black, stop                                         | Linux, Xvfb screenshots                 | Looks right                                                          |
| Unit tests incl. ImageIO, CoreGraphics PDF and AVFoundation probe                                                                | macOS CI                                | Pass                                                                 |
| `cargo clippy --all-targets`, Linux and `aarch64-apple-darwin`; CI clippy on Rust 1.100                                          | Linux, CI                               | 0 warnings                                                           |
| Playback UI (transport bar, K, auto-advance, music badge, time left) with the fake player                                        | Linux, Xvfb screenshots                 | Looks right                                                          |
| PPTX/DOCX/XLSX through LibreOffice, Width view, zoom, attached music, music menu                                                 | Linux, Xvfb screenshots                 | Looks right                                                          |
| Phone page in headless Chromium: preview frames, zoom/pan/pinch reach the audience                                               | Linux, Playwright                       | Pass                                                                 |
| "Chiếu ra đâu?" chooser, window mode, deck played by the fake app to the next item                                               | Linux, Xvfb screenshots                 | Looks right                                                          |
| 1000×650 window with a long deck name: inspector stays put, name cut, notes wrap, stacked                                        | Linux, Xvfb screenshots                 | Looks right                                                          |
| Fake PowerPoint in window mode plays; Keynote deck in window mode → stills + toast                                               | Linux, Xvfb screenshots                 | Looks right                                                          |
| Start/stop script order, optional steps failing, deck closed on end/failure/quit                                                 | Linux, unit tests                       | Pass                                                                 |
| Update check against the real GitHub API (no release yet: "Chưa có bản phát hành")                                               | Linux, Xvfb screenshot                  | Pass                                                                 |
| `--self-test-media`: AVPlayer plays fixture video and audio to the end, frames arrive                                            | macOS CI                                | Pass: video 2.00 s, 36 frames, rgb(0, 80, 255); audio 1.45 s         |
| Universal build, DMG, size budget                                                                                                | macOS CI                                | Pass: DMG 6.09 MB                                                    |
| Finder open + Dock quit smoke test                                                                                               | macOS CI                                | Pass                                                                 |

**0.6.0 release:** `v0.6.0` points at dedf503 on `claude/zen-mccarthy-qdrw8i` (not merged
into `main` yet). The release run was dropped for lack of Apple-silicon runners; a manual
run with `--ref v0.6.0 -f release_tag=v0.6.0 -f runner=macos-15-intel` attached the DMG and
`.sha256` (use the tag as the ref: `main` does not have 0.6.0). Installed on the owner's Mac.

**0.6.1 release:** `v0.6.1` points at cd3b46b on the same branch, built the same way (`--ref v0.6.1`),
DMG hash and code signature checked. It is Latest. The export AppleScript used `before`, a reserved word, as a variable, so every
Office/iWork export failed to compile (-2741). It showed when DT Office's own conversion
failed with "export did not produce a file": DT Office wrote the PDF, then hung or reported
failure (fixed in DT Office 1.1.4, bug 10 in its HANDOFF.md).

**Fixed in DT Office 1.1.3, present in 1.1.2:** with its main window closed but the app still
running, `present` fails with "GenOffice cannot open …" (bug 8 in DT Office's HANDOFF.md,
fixed in 1.1.3).

**Not verified by a person on a real Mac yet:**

- what the UI looks like on macOS (fonts, emoji fallback, OpenGL renderer);
- video on a real second display;
- background-music ducking by ear;
- the phone remote over real Wi-Fi, and pinch on a real phone;
- conversion through Keynote, Pages, Numbers and Microsoft PowerPoint, Word, Excel
  (the AppleScript, especially Office's `save … as PDF` terms and HFS output path,
  the Automation prompt, Office's Grant Access prompt for the cache folder, iWork
  writing there through the event's file reference), and the LaunchServices and
  by-name lookups;
- conversion through the `genoffice` inside the installed DT Office.app (only a
  Linux dev build was run), and "✎ Sửa trong DT Office";
- DT Office playing decks on a Mac: launch with `open -g`, the show window at the
  `status` level over a second display's menu bar while DT Show is in front,
  window mode over DT Show's audience rect, keys staying with DT Show, and DT
  Office's "Chiếu bằng DT Show" button;
- trackpad pinch and two-finger scroll in the live preview and audience window;
- the update install: download, `.sha256` check, `hdiutil`/`ditto` swap of the
  bundle in /Applications, relaunch (0.2.0 → 0.3.0 is the first real run);
- PowerPoint and Keynote driven by the scripts in `slideshow.rs` (start at a slide,
  next/previous, the poll's slide number and end detection, PowerPoint's folder
  access prompt), PowerPoint's window mode and its `left position`/`top`/`width`/
  `height` terms, whether moving the deck's window really picks the show's screen,
  whether PowerPoint's show stays up when DT Show takes the front, which screen
  Keynote presents on, and whether DT Show's audience window covers the app's show
  for black-out;
- "Cửa sổ đang mở": the Screen Recording prompt, real windows' titles and pictures,
  capture CPU at 15 fps for a 4K window, windows on another Space or minimized;
- the light look on macOS (Inter, emoji in the kind discs);
- the audience window covering a second display and the Mac's own screen
  (`platform::cover_display`): level above the menu bar, menu bar and Dock hidden on
  the main screen, Dock click bringing the operator window back.

Do these first on a Mac with a projector or TV.

## Size

The budget is 10 MiB for the DMG, in line with comparable Mac presentation apps.

Measures taken:

- glow renderer instead of wgpu;
- no egui default fonts;
- an Inter subset;
- OS frameworks instead of the `image` and `hayro` crates on macOS;
- env_logger without regex;
- an `opt-level = "s"` release profile with per-crate `opt-level = 3`;
- fat LTO;
- an LZMA DMG.

Result of CI run 50580894100. Each run's numbers are in the "Size budget" step
summary of `macOS`. The `size-and-performance` skill
(`.claude/skills/`) explains how to keep them there.

| Part             | Before (wgpu, bundled decoders and fonts) | Now         |
| ---------------- | ----------------------------------------- | ----------- |
| `dt-show` arm64  | not measured                              | 8.31 MB     |
| `dt-show` x86_64 | not measured                              | 9.15 MB     |
| universal binary | not measured                              | 17.59 MB    |
| DMG              | about 22 MB                               | **6.09 MB** |

That leaves about 4 MB of headroom under the 10 MiB budget.

## Repository and licensing

- Public repository: <https://github.com/dtoffice1921/dt-show>. It was split out of
  the private DT Office repo (`rust/dt-show`) with `git subtree split`, so the history
  of the app came along.
- Workflows: `CI` (Linux: fmt, clippy for Linux and macOS targets, tests, license
  notices up to date) and `macOS` (tests, DMG, size budget, media
  self-test, smoke test, release on tags). macOS runner minutes are free for public
  repositories.
- Code: MIT, copyright holder "DT Office" (`LICENSE`, `Cargo.toml`, `Info.plist`,
  the About box in `platform.rs`). Change all four together if the holder changes.
- Font: Inter subset, SIL OFL 1.1 (`assets/fonts/OFL.txt`); Inter has no Reserved
  Font Name, so the subset may keep the name.
- Dependencies: all permissive (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0). One
  crate is dual "Apache-2.0 OR GPL-2.0-only"; the notices use Apache-2.0.
  `THIRD-PARTY-LICENSES.html` is generated by cargo-about 0.9.3 from `about.toml` and
  `about.hbs`. It ships inside the app (`Resources/`) together with `LICENSE.txt`
  and `Inter-OFL.txt`, and the menu item DT Show › Giấy phép mã nguồn mở… opens it.
- Test fixtures were generated for the tests (ffmpeg test sources, solid-color
  images); there is no third-party media in the repo.

## Releasing

1. Every push to `main` or a `claude/**` branch makes the `macOS` workflow upload
   `DT-Show-<version>.dmg` as the `DT-Show-macOS` artifact. A release published on
   the website (Releases → Draft a new release, new tag `v<version>`) or a pushed
   tag `v*` gets the DMG and `DT-Show-<version>.dmg.sha256` attached a few minutes
   later. CI fails if the tag is not `v` (or `V`) + the `Cargo.toml` version.
   Empty release notes are filled from the version's `CHANGELOG.md` section. If
   that run failed or the release has no DMG, run the `macOS` workflow by hand
   (Actions → macOS → Run workflow, or the API dispatch) on `main` with
   `release_tag` set to the release's tag: it builds `main` and attaches the files.
   Wait for the push run on `main` to finish first: both share a concurrency group
   and the later one cancels the earlier. When GitHub has no Apple-silicon runner
   free, the job is cancelled after ~15 minutes with "The job was not acquired by
   Runner of type hosted" (it happened three times in a row on 2026-12-21). Then
   run the workflow by hand with `runner` set to `macos-15-intel`: it builds the
   same universal DMG and runs the self-tests on the Intel slice.
2. The in-app updater ("Kiểm tra cập nhật") then offers that release to every
   installed copy with an older version. Each release needs a higher version and a
   `CHANGELOG.md` section (CLAUDE.md, "With every change").
3. The build is ad-hoc signed: on another Mac the first launch needs right-click →
   Open.
4. For a normal launch, set `DT_SHOW_SIGN_IDENTITY` (Developer ID Application) and
   `DT_SHOW_NOTARY_PROFILE` and run `macos/build-app.sh` on a Mac with that
   certificate. This needs an Apple Developer account. CI has no signing secrets.
5. Bump `version` in `Cargo.toml`; `build-app.sh` writes it and the git commit count
   into `Info.plist`.

## Open decisions and next steps

1. **Real-Mac pass**: run the checks listed under "Not verified".
2. **Releases so far**: `V0.2.0` (capital V; its DMG came from a manual
   `release_tag` run) and `v0.3.0` (normal path). Updating 0.2.0 → 0.3.0 with
   "Kiểm tra cập nhật" is the first real test of the updater; installs older than
   0.2.0 need the DMG once by hand. A release made on the website starts two
   `macOS` runs (the `release` event and the tag push) in one concurrency group:
   one shows as cancelled, the other attaches the files. That is expected.
   **0.3.1** answers the owner's second real-Mac report (EPERM copying the PDF out
   of PowerPoint's container; Keynote in the Dock but "not installed") and adds
   the log; released as `v0.3.1`. **0.3.2**: the owner's third report
   (PowerPoint no longer played since 0.3.0; Keynote windows left open). It was
   never released on its own: **0.4.0** includes it and adds DT Office conversion
   (released as `v0.4.0`, DMG attached).
   **0.5.0** plays decks in DT Office; it needs a DT Office built from
   `dtoffice1921/dt-office-private` branch `claude/zen-mccarthy-qdrw8i` (control
   protocol 2); released as `v0.5.0` (DMG 6.8 MB). **0.6.0**: open-windows items,
   the new look, and the fix for the owner's report "a 57-slide deck shows 1/57 but
   stays on slide 1" (DT Office 1.1.2's "DTOffice" userData folder). It pairs with
   DT Office 1.1.2 (branch `claude/merge-release-1.1.0-179783328224544`, which also
   fixes `present` for decks in temporary folders). Released as
   `v0.6.0`. **0.6.1** fixes the Office/iWork export scripts (released as
   `v0.6.1`, after DT Office 1.1.4, which its notes name).
3. **DT Show ↔ DT Office, next**: black-out could go to DT Office's show (`show
black`/`unblack` exist) instead of DT Show's audience window covering it; DT
   Office could say when a deck changed so DT Show refreshes its stills; a "Chiếu
   bằng DT Show" that also starts the show right away.
4. **Window capture, next**: ScreenCaptureKit (`SCStream`) instead of the
   deprecated `CGWindowListCreateImage` once macOS 12.3 is an acceptable floor;
   capturing a whole display; audio of the captured app.
5. **Camera item**: `AVCaptureSession` + `AVCaptureVideoDataOutput`, same texture path.
   Needs an `NSCameraUsageDescription`.
6. **Remember the output across launches**: the "Chiếu ra đâu?" choice is kept only
   while the app runs (there is no preferences file yet).
7. Video niceties: start/end trim points, fade in/out on the picture, a playlist of
   background tracks.
