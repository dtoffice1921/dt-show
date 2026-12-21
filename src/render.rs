//! Program rendering. All sizes are in a 1920×1080 reference frame scaled by
//! `s`, so the audience screen, the live preview and the next preview match exactly.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2,
    vec2,
};

use crate::codec::PDF_RENDER_SIDE;
use crate::live::{ActiveTransition, Live, content_min, format_remaining};
use crate::media::{Media, MediaKey};
use crate::model::{
    Corner, Cursor, Fit, Item, ItemKind, Overlays, PageCut, PageView, Rgb, Show, TransitionKind,
    rotated_size,
};

pub const CANVAS_W: f32 = 1920.0;
pub const CANVAS_H: f32 = 1080.0;

fn app_epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Largest 16:9 frame centered in `outer`.
pub fn fit_canvas(outer: Rect) -> Rect {
    let aspect = CANVAS_W / CANVAS_H;
    let size = if outer.width() / outer.height().max(1.0) > aspect {
        vec2(outer.height() * aspect, outer.height())
    } else {
        vec2(outer.width(), outer.width() / aspect)
    };
    Rect::from_center_size(outer.center(), size)
}

fn rgb(c: Rgb) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Who is looking: operator previews show loading/error hints.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// The real audience screen: never shows diagnostic text.
    Public,
    Operator,
}

/// Paints the full program: black base, the live item (with transition and zoom),
/// drawings, laser and overlays.
pub fn paint_program(
    painter: &Painter,
    canvas: Rect,
    show: &Show,
    live: &Live,
    media: &mut Media,
    who: Audience,
) {
    let painter = painter.with_clip_rect(canvas.intersect(painter.clip_rect()));
    painter.rect_filled(canvas, 0.0, Color32::BLACK);
    let now = Instant::now();
    let current = if live.blackout { None } else { live.current };

    // Content area after zooming in on `zoom_focus`.
    let content = zoomed_rect(canvas, live.zoom, live.zoom_focus);

    match live.transition.filter(|t| t.progress(now) < 1.0) {
        Some(tr) => paint_transition(
            &painter, canvas, content, show, live, media, who, tr, current, now,
        ),
        None => {
            if let Some(c) = current {
                paint_cursor(&painter, content, show, live, media, who, c, 1.0, now);
            }
        }
    }

    if let Some(c) = current
        && let Some(item) = show.items.get(c.index)
    {
        if let Some(strokes) = live.strokes.get(&(item.id, c.step)) {
            for s in strokes {
                paint_stroke(&painter, content, s);
            }
        }
        if let Some(s) = &live.drawing {
            paint_stroke(&painter, content, s);
        }
    }
    if let Some(p) = live.laser {
        let s = canvas.height() / CANVAS_H;
        let at = denorm(content, p);
        painter.circle_filled(at, 26.0 * s, Color32::from_rgba_unmultiplied(255, 0, 0, 60));
        painter.circle_filled(at, 11.0 * s, Color32::from_rgb(255, 40, 40));
    }

    // Black / not started: the audience sees nothing, overlays included.
    if current.is_some() {
        paint_overlays(&painter, canvas, &show.overlays, media);
    }
}

/// Where the content goes when zoomed `zoom`× with the content point `focus`
/// (normalized) at the middle of the frame. It always covers the whole frame.
pub fn zoomed_rect(canvas: Rect, zoom: f32, focus: Pos2) -> Rect {
    let (min, zoom) = content_min(zoom, focus);
    Rect::from_min_size(
        canvas.min + vec2(min.x * canvas.width(), min.y * canvas.height()),
        canvas.size() * zoom,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_transition(
    painter: &Painter,
    canvas: Rect,
    content: Rect,
    show: &Show,
    live: &Live,
    media: &mut Media,
    who: Audience,
    tr: ActiveTransition,
    to: Option<Cursor>,
    now: Instant,
) {
    let t = tr.progress(now);
    // Within one PDF page (halves, fit-width bands) the view pans instead.
    if let (Some(from), Some(to)) = (tr.from, to)
        && from.index == to.index
        && let Some(item) = show.items.get(to.index)
        && let ItemKind::Pdf {
            path,
            view,
            rotation,
            ..
        } = &item.kind
        && let Some(cuts) = media.page_cuts(path, *view, *rotation)
        && let (Some(a), Some(b)) = (cuts.get(from.step), cuts.get(to.step))
        && a.page == b.page
    {
        let lerp = |x: f32, y: f32| x + (y - x) * t;
        let cut = PageCut {
            page: a.page,
            y0: lerp(a.y0, b.y0),
            y1: lerp(a.y1, b.y1),
        };
        painter.rect_filled(content, 0.0, Color32::BLACK);
        paint_page(painter, content, path, *rotation, cut, 1.0, media, who);
        return;
    }
    match tr.kind {
        TransitionKind::Slide => {
            let dx = canvas.width() * tr.direction;
            if let Some(from) = tr.from {
                let r = canvas.translate(vec2(-dx * t, 0.0));
                paint_cursor(painter, r, show, live, media, who, from, 1.0, now);
            }
            let r = content.translate(vec2(dx * (1.0 - t), 0.0));
            match to {
                Some(c) => paint_cursor(painter, r, show, live, media, who, c, 1.0, now),
                None => {
                    painter.rect_filled(r, 0.0, Color32::BLACK);
                }
            }
        }
        // Fade: old scene fully drawn, new scene on top with rising opacity.
        TransitionKind::Fade | TransitionKind::Cut => {
            if let Some(from) = tr.from {
                paint_cursor(painter, canvas, show, live, media, who, from, 1.0, now);
            }
            match to {
                Some(c) => paint_cursor(painter, content, show, live, media, who, c, t, now),
                None => {
                    painter.rect_filled(canvas, 0.0, Color32::BLACK.gamma_multiply(t));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_cursor(
    painter: &Painter,
    rect: Rect,
    show: &Show,
    live: &Live,
    media: &mut Media,
    who: Audience,
    c: Cursor,
    alpha: f32,
    now: Instant,
) {
    let Some(item) = show.items.get(c.index) else {
        return;
    };
    // The live item counts from when it went live; an outgoing scene shows its start state.
    let elapsed = if Some(c.index) == live.current.map(|c| c.index) {
        now.saturating_duration_since(live.item_started)
    } else {
        Duration::ZERO
    };
    paint_item(painter, rect, item, c.step, elapsed, alpha, media, who);
}

/// Paints one item into `rect` (already 16:9).
#[allow(clippy::too_many_arguments)]
pub fn paint_item(
    painter: &Painter,
    rect: Rect,
    item: &Item,
    step: usize,
    elapsed: Duration,
    alpha: f32,
    media: &mut Media,
    who: Audience,
) {
    let s = rect.height() / CANVAS_H;
    let a = |c: Color32| c.gamma_multiply(alpha);
    match &item.kind {
        ItemKind::Section { .. } => {}
        ItemKind::Image { path, fit, .. } => {
            painter.rect_filled(rect, 0.0, a(Color32::BLACK));
            let key = MediaKey::image(path);
            paint_texture(painter, rect, &key, *fit, alpha, media, who);
        }
        ItemKind::ImageFolder {
            path,
            interval_secs,
            fit,
        } => {
            painter.rect_filled(rect, 0.0, a(Color32::BLACK));
            let images = media.folder_images(path);
            if images.is_empty() {
                if who == Audience::Operator {
                    hint(painter, rect, "Thư mục không có ảnh", alpha);
                }
                return;
            }
            let interval = interval_secs.max(0.5);
            let pos = elapsed.as_secs_f32() / interval;
            let idx = pos as usize % images.len();
            let next = (idx + 1) % images.len();
            paint_texture(
                painter,
                rect,
                &MediaKey::image(&images[idx]),
                *fit,
                alpha,
                media,
                who,
            );
            // Cross-fade into the next image over the last half second.
            let fade = ((pos.fract() * interval) - (interval - 0.5)) / 0.5;
            let next_key = MediaKey::image(&images[next]);
            media.prefetch(&next_key);
            if fade > 0.0 && images.len() > 1 {
                paint_texture(
                    painter,
                    rect,
                    &next_key,
                    *fit,
                    alpha * fade.min(1.0),
                    media,
                    Audience::Public,
                );
            }
        }
        ItemKind::Pdf {
            path,
            view,
            rotation,
            ..
        } => {
            painter.rect_filled(rect, 0.0, a(Color32::BLACK));
            let cuts = media.page_cuts(path, *view, *rotation);
            let cut = cuts
                .as_ref()
                .and_then(|c| c.get(step).copied())
                .unwrap_or(PageCut {
                    page: if *view == PageView::Page { step } else { 0 },
                    y0: 0.0,
                    y1: 1.0,
                });
            let hires = paint_page(painter, rect, path, *rotation, cut, alpha, media, who);
            // The page after this one, at the same sharpness, so Next never waits.
            let next = cuts
                .as_ref()
                .and_then(|c| c.iter().find(|n| n.page > cut.page).map(|n| n.page));
            if let Some(page) = next {
                media.prefetch(&MediaKey::pdf_page(path, page, hires));
            }
        }
        ItemKind::Text {
            text,
            size,
            color,
            background,
        } => {
            painter.rect_filled(rect, 0.0, a(rgb(*background)));
            let mut job = egui::text::LayoutJob::simple(
                text.clone(),
                FontId::proportional((size * s).max(1.0)),
                a(rgb(*color)),
                rect.width() * 0.86,
            );
            // Center every line; the galley is then anchored on its horizontal center.
            job.halign = Align::Center;
            let galley = painter.layout_job(job);
            let pos = pos2(rect.center().x, rect.center().y - galley.size().y / 2.0);
            painter.galley(pos, galley, a(rgb(*color)));
        }
        ItemKind::Countdown {
            label,
            seconds,
            background,
            ..
        } => {
            painter.rect_filled(rect, 0.0, a(rgb(*background)));
            let remaining = Duration::from_secs(*seconds as u64).saturating_sub(elapsed);
            if !label.is_empty() {
                painter.text(
                    rect.center() - vec2(0.0, 200.0 * s),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(64.0 * s),
                    a(Color32::from_gray(210)),
                );
            }
            painter.text(
                rect.center() + vec2(0.0, 40.0 * s),
                Align2::CENTER_CENTER,
                format_remaining(remaining),
                FontId::monospace(260.0 * s),
                a(Color32::WHITE),
            );
        }
        ItemKind::Clock { background } => {
            painter.rect_filled(rect, 0.0, a(rgb(*background)));
            let now = chrono::Local::now();
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                now.format("%H:%M:%S").to_string(),
                FontId::monospace(240.0 * s),
                a(Color32::WHITE),
            );
        }
        ItemKind::Whiteboard { background } => {
            painter.rect_filled(rect, 0.0, a(rgb(*background)));
        }
        ItemKind::Windows {
            windows,
            fit,
            background,
        } => {
            painter.rect_filled(rect, 0.0, a(rgb(*background)));
            if windows.is_empty() {
                if who == Audience::Operator {
                    hint(painter, rect, "Chưa chọn cửa sổ nào", alpha);
                }
                return;
            }
            let n = windows.len();
            let (cols, rows) = crate::capture::grid(n);
            // one window fills the screen; several get a margin and gaps
            let gap = if n > 1 { 24.0 * s } else { 0.0 };
            let cell = vec2(
                ((rect.width() - gap * (cols as f32 + 1.0)) / cols as f32).max(1.0),
                ((rect.height() - gap * (rows as f32 + 1.0)) / rows as f32).max(1.0),
            );
            for (i, r) in windows.iter().enumerate() {
                let (cx, cy) = (i % cols, i / cols);
                // a short last row sits in the middle
                let in_row = if cy == rows - 1 { n - cy * cols } else { cols };
                let shift = (cols - in_row) as f32 * (cell.x + gap) / 2.0;
                let at = rect.min
                    + vec2(
                        gap + shift + cx as f32 * (cell.x + gap),
                        gap + cy as f32 * (cell.y + gap),
                    );
                let cell_rect = Rect::from_min_size(at, cell);
                let access = media.windows.has_access();
                let missing = media.windows.is_missing(r);
                match media.windows.texture(r, who == Audience::Public) {
                    Some(tex) => {
                        let (dest, uv) = fit_image(cell_rect, tex.resolution_vec2(), *fit);
                        painter.image(tex.id(), dest, uv, Color32::WHITE.gamma_multiply(alpha));
                    }
                    None if who == Audience::Operator => {
                        let msg = if !access {
                            "Cần quyền Ghi màn hình cho DT Show".to_string()
                        } else if missing {
                            format!("Không thấy cửa sổ\n{}\n(đã đóng hoặc thu nhỏ)", r.label())
                        } else {
                            "Đang chụp cửa sổ…".to_string()
                        };
                        hint(painter, cell_rect, &msg, alpha);
                    }
                    None => {}
                }
            }
        }
        ItemKind::Blank { color } => {
            painter.rect_filled(rect, 0.0, a(rgb(*color)));
        }
        ItemKind::Video { path, fit, .. } => {
            painter.rect_filled(rect, 0.0, a(Color32::BLACK));
            if let Some(frame) = media.playback.frame(item.id) {
                let (dest, uv) = fit_image(rect, frame.resolution_vec2(), *fit);
                painter.image(frame.id(), dest, uv, Color32::WHITE.gamma_multiply(alpha));
            } else {
                // Not playing (next preview) or the first frame is not decoded yet.
                let probe = MediaKey::probe(path);
                if let Some(tex) = media.texture(&probe) {
                    let (dest, uv) = fit_image(rect, tex.resolution_vec2(), *fit);
                    painter.image(tex.id(), dest, uv, Color32::WHITE.gamma_multiply(alpha));
                }
                if who == Audience::Operator {
                    let err = media
                        .playback
                        .error(item.id)
                        .or_else(|| media.error(&probe))
                        .map(str::to_owned);
                    if let Some(e) = err {
                        hint(painter, rect, &format!("Không phát được video\n{e}"), alpha);
                    } else if media.texture(&probe).is_none() {
                        hint(painter, rect, "🎬 Video", alpha);
                    }
                }
            }
        }
        ItemKind::Audio { screen, .. } => {
            painter.rect_filled(rect, 0.0, a(rgb(*screen)));
            if who == Audience::Operator {
                let msg = match media.playback.error(item.id) {
                    Some(e) => format!("♪ {}\nKhông phát được: {e}", item.title),
                    None => format!("♪ {}", item.title),
                };
                hint(painter, rect, &msg, alpha);
            }
        }
    }
}

/// Paints the band `cut` of a PDF page, rotated, fitted inside `rect`. Returns
/// whether the sharper render was asked for.
#[allow(clippy::too_many_arguments)]
fn paint_page(
    painter: &Painter,
    rect: Rect,
    path: &std::path::Path,
    rotation: u16,
    cut: PageCut,
    alpha: f32,
    media: &mut Media,
    who: Audience,
) -> bool {
    let band = (cut.y1 - cut.y0).max(0.01);
    let fit_band = |page: Vec2| {
        let shown = vec2(page.x, page.y * band);
        let scale = (rect.width() / shown.x).min(rect.height() / shown.y);
        Rect::from_center_size(rect.center(), shown * scale)
    };
    // The page size decides the resolution: a page shown larger than the standard
    // render (zoomed in, fit to width) gets the sharper one.
    let ppp = painter.pixels_per_point();
    let hires = media
        .page_sizes(path)
        .and_then(|s| s.get(cut.page).copied())
        .is_some_and(|size| {
            let [w, h] = rotated_size(size, rotation);
            let dest = fit_band(vec2(w, h));
            let longest = dest.width().max(dest.height() / band) * ppp;
            longest > PDF_RENDER_SIDE as f32 * 1.15
        });
    let Some(tex) = media.page_texture(path, cut.page, hires) else {
        if who == Audience::Operator {
            let key = MediaKey::pdf_page(path, cut.page, hires);
            let msg = if media.converting(path) {
                "Đang chuyển tài liệu sang PDF…".to_string()
            } else {
                match media.error(&key) {
                    Some(e) => format!("Không mở được tệp\n{e}"),
                    None => "Đang tải…".to_string(),
                }
            };
            hint(painter, rect, &msg, alpha);
        }
        return hires;
    };
    let [tw, th] = tex.resolution();
    let [w, h] = rotated_size([tw as f32, th as f32], rotation);
    let dest = fit_band(vec2(w, h));
    // Corners of the band on the displayed page, mapped back to the unrotated bitmap.
    let to_uv = |u: f32, v: f32| match (rotation / 90) % 4 {
        1 => pos2(v, 1.0 - u),
        2 => pos2(1.0 - u, 1.0 - v),
        3 => pos2(1.0 - v, u),
        _ => pos2(u, v),
    };
    let tint = Color32::WHITE.gamma_multiply(alpha);
    let mut mesh = egui::Mesh::with_texture(tex.id());
    for (pos, uv) in [
        (dest.left_top(), to_uv(0.0, cut.y0)),
        (dest.right_top(), to_uv(1.0, cut.y0)),
        (dest.right_bottom(), to_uv(1.0, cut.y1)),
        (dest.left_bottom(), to_uv(0.0, cut.y1)),
    ] {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv,
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
    hires
}

fn paint_texture(
    painter: &Painter,
    rect: Rect,
    key: &MediaKey,
    fit: Fit,
    alpha: f32,
    media: &mut Media,
    who: Audience,
) {
    if let Some(tex) = media.texture(key) {
        let img = tex.resolution_vec2();
        let (dest, uv) = fit_image(rect, img, fit);
        painter.image(tex.id(), dest, uv, Color32::WHITE.gamma_multiply(alpha));
    } else if who == Audience::Operator {
        let msg = match media.error(key) {
            Some(e) => format!("Không mở được tệp\n{e}"),
            None => "Đang tải…".to_string(),
        };
        hint(painter, rect, &msg, alpha);
    }
}

/// Returns (destination rect, uv rect) for contain or cover fitting.
fn fit_image(rect: Rect, img: Vec2, fit: Fit) -> (Rect, Rect) {
    let full_uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if img.x <= 0.0 || img.y <= 0.0 {
        return (rect, full_uv);
    }
    let sx = rect.width() / img.x;
    let sy = rect.height() / img.y;
    match fit {
        Fit::Contain => (
            Rect::from_center_size(rect.center(), img * sx.min(sy)),
            full_uv,
        ),
        Fit::Cover => {
            let scale = sx.max(sy);
            let shown = vec2(
                rect.width() / (img.x * scale),
                rect.height() / (img.y * scale),
            );
            let uv = Rect::from_center_size(pos2(0.5, 0.5), shown);
            (rect, uv)
        }
    }
}

/// A centred note inside `rect`, wrapped to its width and clipped to it, so a long
/// message never spills over a neighbouring preview.
pub fn note(painter: &Painter, rect: Rect, msg: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple(
        msg.to_owned(),
        FontId::proportional(size),
        color,
        (rect.width() - 24.0).max(40.0),
    );
    job.halign = egui::Align::Center;
    let galley = painter.layout_job(job);
    let top = (rect.center().y - galley.size().y / 2.0).max(rect.top());
    painter
        .with_clip_rect(rect.intersect(painter.clip_rect()))
        .galley(pos2(rect.center().x, top), galley, Color32::WHITE);
}

fn hint(painter: &Painter, rect: Rect, msg: &str, alpha: f32) {
    let size = (rect.height() / 18.0).clamp(10.0, 28.0);
    note(
        painter,
        rect,
        msg,
        size,
        Color32::from_gray(160).gamma_multiply(alpha),
    );
}

pub fn denorm(rect: Rect, p: Pos2) -> Pos2 {
    rect.min + vec2(p.x * rect.width(), p.y * rect.height())
}

pub fn normalize(rect: Rect, p: Pos2) -> Pos2 {
    pos2(
        (p.x - rect.min.x) / rect.width(),
        (p.y - rect.min.y) / rect.height(),
    )
}

fn paint_stroke(painter: &Painter, rect: Rect, s: &crate::live::Stroke) {
    let scale = rect.height() / CANVAS_H;
    let mut color = rgb(s.color);
    let mut width = s.width * scale;
    if s.highlighter {
        color = color.gamma_multiply(0.4);
        width *= 3.0;
    }
    let pts: Vec<Pos2> = s.points.iter().map(|p| denorm(rect, *p)).collect();
    if pts.len() == 1 {
        painter.circle_filled(pts[0], width / 2.0, color);
    } else {
        painter.add(Shape::line(pts, Stroke::new(width, color)));
    }
}

fn paint_overlays(painter: &Painter, canvas: Rect, ov: &Overlays, media: &mut Media) {
    let s = canvas.height() / CANVAS_H;
    let margin = 48.0 * s;

    if ov.logo.enabled
        && let Some(path) = &ov.logo.path
        && let Some(tex) = media.texture(&MediaKey::image(path))
    {
        let img = tex.resolution_vec2();
        let h = 110.0 * s;
        let size = vec2(h * img.x / img.y.max(1.0), h);
        let min = match ov.logo.corner {
            Corner::TopLeft => canvas.min + vec2(margin, margin),
            Corner::TopRight => pos2(canvas.max.x - margin - size.x, canvas.min.y + margin),
            Corner::BottomLeft => pos2(canvas.min.x + margin, canvas.max.y - margin - size.y),
            Corner::BottomRight => canvas.max - vec2(margin, margin) - size,
        };
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(tex.id(), Rect::from_min_size(min, size), uv, Color32::WHITE);
    }

    let ticker_h = if ov.ticker.enabled { 70.0 * s } else { 0.0 };

    if ov.lower_third.enabled && !ov.lower_third.name.is_empty() {
        let name = painter.layout_no_wrap(
            ov.lower_third.name.clone(),
            FontId::proportional(52.0 * s),
            Color32::WHITE,
        );
        let role = painter.layout_no_wrap(
            ov.lower_third.role.clone(),
            FontId::proportional(32.0 * s),
            Color32::from_gray(220),
        );
        let pad = vec2(36.0 * s, 20.0 * s);
        let w = name.size().x.max(role.size().x) + pad.x * 2.0;
        let h = name.size().y + role.size().y + pad.y * 2.0 + 6.0 * s;
        let min = pos2(
            canvas.min.x + 96.0 * s,
            canvas.max.y - ticker_h - 90.0 * s - h,
        );
        let bg = Rect::from_min_size(min, vec2(w, h));
        painter.rect_filled(bg, 6.0 * s, Color32::from_black_alpha(200));
        painter.rect_filled(
            Rect::from_min_size(bg.min, vec2(10.0 * s, h)),
            0.0,
            Color32::from_rgb(232, 74, 39),
        );
        let text_min = bg.min + pad;
        let name_h = name.size().y;
        painter.galley(text_min, name, Color32::WHITE);
        painter.galley(text_min + vec2(0.0, name_h + 6.0 * s), role, Color32::WHITE);
    }

    if ov.ticker.enabled && !ov.ticker.text.is_empty() {
        let band = Rect::from_min_max(pos2(canvas.min.x, canvas.max.y - ticker_h), canvas.max);
        painter.rect_filled(band, 0.0, Color32::from_rgb(180, 20, 30));
        let galley = painter.layout_no_wrap(
            ov.ticker.text.clone(),
            FontId::proportional(38.0 * s),
            Color32::WHITE,
        );
        let span = galley.size().x + canvas.width();
        let speed = 160.0 * s; // px per second
        let x = canvas.max.x - (app_epoch().elapsed().as_secs_f32() * speed) % span;
        let clip = painter.with_clip_rect(band.intersect(painter.clip_rect()));
        let y = band.center().y - galley.size().y / 2.0;
        clip.galley(pos2(x, y), galley, Color32::WHITE);
    }
}

/// Outline around a preview.
pub fn preview_frame(painter: &Painter, rect: Rect, color: Color32) {
    painter.rect_stroke(rect, 2.0, Stroke::new(2.0, color), StrokeKind::Outside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_canvas_letterboxes_to_16_9() {
        let r = fit_canvas(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0)));
        assert!((r.width() / r.height() - 16.0 / 9.0).abs() < 1e-3);
        assert_eq!(r.width(), 1000.0);
        assert_eq!(r.center(), pos2(500.0, 500.0));
    }

    #[test]
    fn cover_crops_uv_and_contain_keeps_aspect() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
        let (dest, uv) = fit_image(rect, vec2(1000.0, 1000.0), Fit::Contain);
        assert_eq!(dest.size(), vec2(1080.0, 1080.0));
        assert_eq!(uv.size(), vec2(1.0, 1.0));
        let (dest, uv) = fit_image(rect, vec2(1000.0, 1000.0), Fit::Cover);
        assert_eq!(dest, rect);
        assert!((uv.height() - 1080.0 / 1920.0).abs() < 1e-4);
    }

    #[test]
    fn zoom_keeps_content_covering_canvas() {
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
        assert_eq!(zoomed_rect(canvas, 1.0, pos2(0.5, 0.5)), canvas);
        let z = zoomed_rect(canvas, 2.0, pos2(0.5, 0.5));
        assert_eq!(z.center(), canvas.center());
        assert_eq!(z.size(), canvas.size() * 2.0);
    }

    #[test]
    fn zoom_clamps_at_the_edges() {
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
        let z = zoomed_rect(canvas, 3.0, pos2(0.0, 0.0));
        assert_eq!(z.min, Pos2::ZERO);
        let z = zoomed_rect(canvas, 2.0, pos2(1.0, 1.0));
        assert_eq!(z.max, canvas.max);
    }
}
