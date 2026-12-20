---
name: size-and-performance
description: Keep DT Show's Mac download under 10 MiB and its frame loop cheap. Use before adding or upgrading a dependency, adding a media format or decoder, touching the release profile, fonts or renderer, when the size-budget CI step fails, or when the app feels slow (high CPU, dropped video frames, laggy UI).
---

# DT Show: size and performance

Comparable Mac presentation apps download in under 10 MB; DT Show should too.
DT Show's DMG budget is **10 MiB**. `macos/size-report.sh` enforces it in CI and
writes a size table to the job summary. Performance goal: 1080p60 video plus the
operator UI on a base Apple Silicon or 2018 Intel Mac, and zero redraws when idle.

## Size workflow

1. **Measure first.** Use the per-crate breakdown on Linux; it is close enough to rank crates:

   ```sh
   cargo install cargo-bloat --locked
   CARGO_PROFILE_RELEASE_STRIP=false cargo bloat --release --crates -n 40
   ```

   The real numbers come from the macOS workflow's "Size budget" step: per-arch
   binaries, universal binary, `.app`, DMG. On a Mac, run
   `macos/build-app.sh && macos/size-report.sh`.

2. **Decide where the code should come from**, in this order:
   1. **A macOS framework**: zero bytes shipped, often hardware accelerated.
      - Images: ImageIO.
      - PDF: CoreGraphics.
      - Video and audio: AVFoundation.
      - Text and fallback fonts: CoreText (via `system_fonts`).
      - Further candidates: ScreenCaptureKit (window capture), AVCaptureSession (camera).
        Bind through the `objc2-*` crates with `default-features = false` and only the
        header features you call. Unused features only cost compile time, but keep the
        list honest.
   2. **Code we write**, when it is small (a few hundred lines).
   3. **A crate**: last resort on macOS. Put it under
      `[target.'cfg(not(target_os = "macos"))'.dependencies]` when only the Linux
      dev build needs it, as `image` and `hayro` are.
3. **Trim features.**
   - `default-features = false` on anything large (eframe, egui, axum, env_logger).
   - Check `cargo tree -e features -i <crate>` for what pulled a feature in.
   - Watch for duplicated major versions with `cargo tree -d --target aarch64-apple-darwin`.
4. **Re-measure** and put the before and after numbers in the commit message.

### Things already decided (do not undo without measuring)

| Choice                                                   | Saves        | Note                                      |
| -------------------------------------------------------- | ------------ | ----------------------------------------- |
| glow (OpenGL) renderer instead of wgpu                   | ~3 MB/arch   | Switch back only if Apple removes OpenGL. |
| No `default_fonts`                                       | ~1.2 MB      | System fallback covers emoji and symbols. |
| Inter subset (`assets/fonts/subset.sh`)                  | 455 KB       | Add ranges there if a glyph is missing.   |
| ImageIO / CoreGraphics / AVFoundation on macOS           | ~3.5 MB/arch | `image` + `hayro` only on Linux.          |
| `env_logger` without default features                    | ~0.6 MB      | Drops regex.                              |
| `opt-level = "s"`, fat LTO, `codegen-units = 1`, `strip` | 20–30%       | Hot crates keep `opt-level = 3`.          |
| LZMA DMG (`hdiutil -format ULMO`)                        | ~15% vs UDZO | Needs macOS 10.15+; the app targets 11.   |

`panic = "abort"` would save more but is **not** used: a panic in a remote
connection or worker thread should not take down a live show.

## Performance rules

- **UI thread budget: a few milliseconds per frame.** Anything that can take longer
  goes to the media worker (`media.rs`) or to the OS.
- **Decode at display size.**
  - Images use ImageIO's thumbnail API at ≤ 3840 px, which never builds a full-size bitmap.
  - PDF pages render at 2400 px.
  - Video frames come out of `AVPlayerItemVideoOutput` already scaled to ≤ 1920 px by
    VideoToolbox, so 4K costs the same as 1080p.
- **One decode, many views.** A playing video owns one texture. The audience
  window, the live preview and the stage display all draw it. Never open a second
  player for a preview; previews use the poster frame (`Part::Probe`).
- **Repaint on demand.** `ctx.request_repaint()` only while something moves:
  transitions, a playing video, the ticker, an image-folder slideshow. Use
  `request_repaint_after` for clocks. Check with an idle show: CPU should be near 0%.
- **No per-frame allocations in steady state** beyond the video frame itself.
  Cache galleys and textures, and look things up by id rather than cloning items.
- **Hot loops in our crate get `opt-level = 3`** (already set for `dt-show`,
  `egui`, `epaint`, `egui_glow`). If a new dependency runs every frame, add it to
  the overrides in `Cargo.toml`.

### Profiling

- **macOS:** `xcrun xctrace record --template 'Time Profiler' --launch -- "target/macos/DT Show.app"`,
  or Instruments. For video, also watch "GPU" and "Energy Impact" in Activity Monitor.
- **Linux:** `cargo build --release && perf record -g target/release/dt-show`, with
  `DT_SHOW_FAKE_MEDIA=1` for a synthetic video load.
- **Frame time:** egui's `ctx.input(|i| i.unstable_dt)`, logged temporarily.

## Checklist for a change that touches size or speed

- [ ] Ran `cargo bloat` (or read the CI size table) before and after.
- [ ] New dependency is macOS-gated, Linux-gated, or justified in the commit message.
- [ ] New dependency has a license from `about.toml`, and `THIRD-PARTY-LICENSES.html` was regenerated.
- [ ] `cargo clippy --all-targets` is clean on Linux and on `--target aarch64-apple-darwin`.
- [ ] The macOS workflow is green: size budget, `--self-test-media` and smoke test.
- [ ] Idle CPU is still ~0% and video still plays at full frame rate.
