# CLAUDE.md: DT Show

Guidance for AI agents and contributors working on DT Show, a Rust presentation
app for the Mac (event playlist, audience screen, phone remote, stage display).
Read `HANDOFF.md` for the current state and open work.

## With every change (do this without being asked)

The owner asked for these once so they never have to repeat them:

1. **Update `HANDOFF.md`** in the same commit as the change: what changed and how it
   works, the verification table (what was tested where, what passed), what is
   still unverified on a real Mac, and the open next steps. Bump its
   "_Last updated_" date.
2. **Ship it through the in-app updater.** "Kiểm tra cập nhật" installs the newest
   GitHub release whose tag is newer than the running version, so every change
   that reaches users needs:
   - a higher `version` in `Cargo.toml` (patch for fixes, minor for features),
     with `Cargo.lock` rebuilt and `THIRD-PARTY-LICENSES.html` regenerated
     (`cargo about generate -o THIRD-PARTY-LICENSES.html about.hbs`): it lists
     the app's own version, so CI fails on a bump without it;
   - a `## <version>` section at the top of `CHANGELOG.md`, in Vietnamese and in
     the user's terms: CI copies it into the release notes and the update window
     shows it;
   - a release tagged `v<version>` (the `Cargo.toml` version, or CI fails).
     This cloud environment cannot push tags: tell the owner to create the release
     on the website from the merged commit; CI then attaches the DMG and its
     `.sha256`. Check the release has both files (`gh api .../releases`); if not,
     dispatch the `macOS` workflow on `main` with `release_tag` (HANDOFF.md,
     "Releasing"). Never remove the `.sha256` asset or the tag check: the updater
     refuses a DMG it cannot verify.

## Ground rules

1. **macOS is the product; Linux and Windows are development builds.** Ship features
   for the Mac first. On Linux the app runs for UI work and tests (video and audio
   are faked there, see below). Do not add a Windows- or Linux-only feature.
2. **Size budget: the DMG stays under 10 MiB.** CI fails above it
   (`macos/size-report.sh`). Before adding a dependency, follow the
   `size-and-performance` skill (`.claude/skills/size-and-performance/SKILL.md`):
   measure, prefer a macOS framework over a Rust crate, trim features.
3. **Never block the UI thread.** File decoding runs on the media worker
   (`media.rs`). AVFoundation and the OS do video and audio decoding. The UI
   thread only uploads finished pixels.
4. **Repaint only when something moves.** `needs_animation()` and
   `Playback::sync` request repaints. An idle app must not redraw at 60 fps.
5. **UI strings are Vietnamese; code comments and docs are English.** Test
   assertion messages may be Vietnamese.
6. **The `.dtshow` format is a promise.** Every new field gets `#[serde(default)]`
   (or `default = "…"`), so files from older versions still open. Bump
   `FORMAT_VERSION` only for breaking changes. Media paths next to the show file
   are saved relative (`Show::save`).
7. **The audience never sees operator UI.** `Audience::Public` paints no hints,
   errors or loading text. Black-out hides everything, overlays included.
8. **The remote stays local and token-gated.** It is off by default, uses a new
   token on every start, and a WebSocket without the token gets 401. Do not add
   cloud services or telemetry. The only request that leaves the network is the
   update check (`update.rs`), made only when the operator clicks "Kiểm tra cập
   nhật", to GitHub over HTTPS with a generic User-Agent. Never make it automatic
   or send anything about the user or their shows.
9. **Licenses travel with the app.**
   - The code is MIT (`LICENSE`).
   - Dependencies must be permissive: the accepted list is in `about.toml`.
   - After changing dependencies, run
     `cargo about generate -o THIRD-PARTY-LICENSES.html about.hbs` and commit the
     result. CI fails if the file is stale.
   - `build-app.sh` copies it, `LICENSE` and the font's `OFL.txt` into the app,
     shown under DT Show › Giấy phép mã nguồn mở….
   - Only add media you made or that is CC0, never stock clips or logos. Test
     fixtures are generated (ffmpeg test sources, solid-color images).
10. **Documents are converted by apps already on the Mac, never by a bundled
    engine.** `convert.rs` drives Keynote/Pages/Numbers (AppleScript through
    `osascript`) or LibreOffice (`soffice --headless`), off the UI thread, and caches
    the PDF by path, size and mtime. Everything after conversion is the PDF path.
    Decks that must keep animations play in PowerPoint/Keynote, driven by
    AppleScript (`slideshow.rs`); never parse or render PPTX in DT Show.

## Layout

```
src/
  main.rs        window setup; `--self-test-media` entry
  model.rs       .dtshow format and playlist navigation (pure, unit-tested)
  live.rs        runtime state: live item, transitions, timers, drawings
  render.rs      paints a 1920×1080 reference frame; shared by audience screen and previews
  media.rs       still-media cache (worker + conversion threads, textures, LRU); owns `Playback`
  convert.rs     Office/iWork documents → PDF (DT Office, Office, iWork, LibreOffice), cache
  dtoffice.rs    DT Office (sister suite) through its bundled `genoffice` CLI
  slideshow.rs   PowerPoint/Keynote plays a deck; worker thread of AppleScripts + poll
  update.rs      "Kiểm tra cập nhật": GitHub latest release, DMG + sha256, swap the .app
  codec/         image / PDF / poster decoding
    apple.rs       ImageIO, CoreGraphics PDF, AVAssetImageGenerator (macOS)
    portable.rs    `image` + `hayro` crates (Linux/Windows dev builds only)
  playback/      live video and audio
    mod.rs         Playback: `main` slot (live item) + `music` slot (background or attached track)
    avf.rs         AVPlayer + AVPlayerItemVideoOutput (macOS)
    fake.rs        synthetic player, `DT_SHOW_FAKE_MEDIA=1`
    tests.rs       playback decisions with a scripted player
  selftest.rs    headless real-player check, run by CI on macOS
  remote.rs      axum HTTP + WebSocket server for phone remote and stage display
  app.rs         egui operator UI, audience and stage windows
  theme.rs       operator UI colors: light (default) and dark palettes, item-kind colors, cards
  capture.rs     "Cửa sổ đang mở" items: list windows, capture them on a thread (CGWindowList)
  platform.rs    macOS menu bar, Finder open-document, Dock quit, run-loop pump
  web/           phone remote and stage pages (prettier-formatted)
assets/fonts/    Inter subset (subset.sh rebuilds it)
macos/           Info.plist, icon, build-app.sh, size-report.sh
tests/fixtures/  tiny media files used by unit tests and the self-test
CHANGELOG.md     release notes per version, Vietnamese (shown in the update window)
```

## Commands

```sh
cargo test                                            # Linux: everything except AVFoundation
cargo clippy --all-targets                            # must stay at 0 warnings
cargo clippy --all-targets --target aarch64-apple-darwin   # type-checks the macOS code from Linux
cargo fmt
DT_SHOW_FAKE_MEDIA=1 cargo run -- path/to/show.dtshow # UI with fake video/audio on Linux
cargo run -- --self-test-media tests/fixtures/blue-2s.mp4 tests/fixtures/tone-1500ms.m4a
macos/build-app.sh && macos/size-report.sh            # on a Mac: universal app, DMG, budget
```

`rustup target add aarch64-apple-darwin x86_64-apple-darwin` makes the macOS
`check`/`clippy` work on Linux without the Apple SDK. Linking needs a Mac, so the
`macOS` workflow is the real test of macOS code. It runs unit tests on
macOS, builds the DMG, checks the size budget, runs `--self-test-media` (plays the
fixtures through AVFoundation to the end) and does a Finder-open / Dock-quit smoke
test. Edit web pages with prettier formatting (`npx prettier --write src/web/*.html`).

## Things that bit before

- winit owns `NSApplication`'s delegate and panics if it is replaced. Extra delegate
  methods are added to winit's class with `class_addMethod` at
  will-finish-launching (`platform.rs`).
- `ctx.text_edit_focused()`, not `wants_keyboard_input()`, decides whether presenter
  keys (arrows, Space, B, K) act. Consume them so Space does not also press a
  focused button.
- `TextEdit::desired_width(f32::INFINITY)`. Using `available_width()` makes side
  panels grow every frame.
- AVFoundation's `AVPlayer` and `AVPlayerItem` are main-thread-only. Rust tests do
  not run on the main thread, so player code is checked by `--self-test-media`, not
  `cargo test`. Asset probing (`codec/apple.rs`) is thread-safe and is unit-tested
  on macOS.
- The renderer is glow (OpenGL) on every platform. wgpu would add about 3 MB per
  architecture. If Apple ever removes OpenGL, switch eframe to `wgpu` (one feature
  flag) and re-check the budget.
- CI takes the newest stable Rust, which may be ahead of the container's
  toolchain, so its clippy can find lints a local run does not (Rust 1.100 added
  `chunks_exact_to_as_chunks`). A red CI after a green local clippy is usually
  this: fix the lint, do not pin an old toolchain.
- A resizable side panel grows to fit its widest row, every frame. A row sized
  from `available_width()` that ends up a few points wider (a label plus buttons
  in `ui.horizontal`) ratchets the panel to its maximum and squeezes the centre.
  Lay such rows out right-to-left with a `truncate()` label in the rest
  (`path_row`), and never put unwrapped file names in a horizontal row.
- Find Mac apps with `platform::app_installed` (bundle id, then name), never by
  a fixed path: users install Keynote and Office elsewhere, and the owner's Keynote
  was not found by id.
- AppleScript compiles the whole script before running it: a term the target app
  does not know fails the whole script, and `try` does not help. Keep the scripts
  a feature needs to terms already proven on a real Mac; put new terms in
  separate optional scripts that only log (`slideshow::start_deck`).
- Never read another app's sandbox container (`~/Library/Containers/<other app>`):
  macOS protects it and the read fails with EPERM. Have the app write where DT
  Show can read (`convert::mac_export`).
- DT Office's control socket is a contract with another repo too (DT Office's
  `packages/cli/src/control-protocol.ts`, `apps/shell/src/main/control-*.ts`,
  `apps/slides/src/main/remote-show.ts`): change `present`/`show` on both sides
  together and bump its `CONTROL_PROTOCOL`; `dtoffice::SHOW_PROTOCOL` is the oldest
  DT Office that DT Show can drive. Only `present` may launch DT Office.
- DT Office looks for its userData under several names (`PACKAGED_PROFILES` and
  `DEV_PROFILES` in DT Office's `packages/cli/src/gui.ts`) and keeps the first one
  with data. `dtoffice::PROFILES` must list every one of them, or DT Show cannot
  find `control.json` and waits out `LAUNCH_TIMEOUT` (0.5.0 knew only "GenOffice"
  and DT Office 1.1.2 writes "DTOffice": decks stuck on slide 1).
- Operator UI colors come from `theme::p()` and `theme::kind_color`, never a raw
  `Color32` in `app.rs` (the light and dark looks must both read). The audience
  picture, previews and the stage display keep their own colors.
- DT Office's `genoffice` CLI is a contract with another repo (DT Office's
  `packages/cli`: `convert` routes, `--json` envelope, exit codes). Check its
  `NODE_ROUTES`/`APP_ROUTES` there before adding a format to `dtoffice::steps`;
  a format it does not route fails with `unsupported`. Converter output is drained
  on threads (`convert::wait`): never `wait()` on a child with piped output.
- Never use a native macOS full-screen Space for the audience window
  (`with_fullscreen` → winit `toggleFullScreen`): on a real Mac it hid the
  operator window and the Dock could not bring it back. `platform::cover_display`
  places a borderless window over the screen instead.
- eframe's glow backend never completes `ViewportCommand::Screenshot` for an
  immediate viewport (the audience window). The phone preview is cut out of a
  screenshot of the main window's live preview instead (`App::capture_preview`).
- Phone gestures are pointer events on the preview canvas (`touch-action: none`).
  `setPointerCapture` can throw; keep it in `try`.
- Zoom keeps the content covering the 16:9 frame (`live::content_min`). Changing
  item resets it (`Live::go_to`).
- There are no bundled default fonts. Inter covers Latin and Vietnamese. Emoji and
  symbols come from the OS font fallback (`system_fonts`). Timers use Menlo, read
  from the system at startup.
