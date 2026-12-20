//! Phone remote and browser stage display on the same Wi-Fi network.
//!
//! - Off until the operator turns it on.
//! - Serves the local network only; nothing is sent to the Internet.
//! - Each start generates a random token embedded in the QR code; WebSockets without it
//!   are refused, so others on the same Wi-Fi cannot take control without the code.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};

pub const DEFAULT_PORT: u16 = 8787;

const REMOTE_HTML: &str = include_str!("web/remote.html");
const STAGE_HTML: &str = include_str!("web/stage.html");

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RemoteCmd {
    Next,
    Prev,
    Black,
    Goto(usize),
    PlayPause,
    StopMusic,
    /// Pinch on the phone: zoom by `factor` around (`x`, `y`), fractions of the frame.
    Zoom {
        factor: f32,
        x: f32,
        y: f32,
    },
    /// Drag on the phone: move the zoomed content by fractions of the frame.
    Pan {
        dx: f32,
        dy: f32,
    },
    ZoomReset,
}

#[derive(Deserialize)]
struct ClientMsg {
    cmd: String,
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    factor: Option<f32>,
    #[serde(default)]
    x: Option<f32>,
    #[serde(default)]
    y: Option<f32>,
    #[serde(default)]
    dx: Option<f32>,
    #[serde(default)]
    dy: Option<f32>,
}

impl ClientMsg {
    fn into_cmd(self) -> Option<RemoteCmd> {
        // Gestures arrive often; drop nonsense instead of letting it reach the view.
        let unit = |v: Option<f32>| v.filter(|v| v.is_finite() && (-1.0..=2.0).contains(v));
        Some(match self.cmd.as_str() {
            "next" => RemoteCmd::Next,
            "prev" => RemoteCmd::Prev,
            "black" => RemoteCmd::Black,
            "goto" => RemoteCmd::Goto(self.index?),
            "play_pause" => RemoteCmd::PlayPause,
            "stop_music" => RemoteCmd::StopMusic,
            "zoom" => RemoteCmd::Zoom {
                factor: self
                    .factor
                    .filter(|f| f.is_finite() && (0.2..=5.0).contains(f))?,
                x: unit(self.x)?,
                y: unit(self.y)?,
            },
            "pan" => RemoteCmd::Pan {
                dx: unit(self.dx)?,
                dy: unit(self.dy)?,
            },
            "zoom_reset" => RemoteCmd::ZoomReset,
            _ => return None,
        })
    }
}

/// Size of the live preview sent to phones (16:9).
pub const PREVIEW_W: usize = 384;
pub const PREVIEW_H: usize = 216;

/// State snapshot pushed to phones and stage displays.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Snapshot {
    pub title: String,
    pub presenting: bool,
    pub blackout: bool,
    pub index: Option<usize>,
    pub current: Option<ItemInfo>,
    pub next: Option<ItemInfo>,
    /// "04:59": time left on the item (countdown, auto-advancing image).
    pub remaining: Option<String>,
    pub remaining_secs: Option<u64>,
    pub item_elapsed: String,
    pub show_elapsed: Option<String>,
    pub stage_message: String,
    pub items: Vec<ListEntry>,
    /// `Some(paused)` while the live item is a video or sound.
    pub media_paused: Option<bool>,
    /// Title of the background music that is playing.
    pub music: Option<String>,
    /// Zoom of the live content in percent (100 = not zoomed).
    pub zoom: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ItemInfo {
    pub title: String,
    pub kind: String,
    pub notes: String,
    pub step: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ListEntry {
    pub title: String,
    pub kind: String,
    pub section: bool,
}

#[derive(Clone)]
struct AppState {
    token: String,
    snapshot: watch::Receiver<String>,
    preview: watch::Receiver<Arc<Vec<u8>>>,
    preview_clients: Arc<AtomicUsize>,
    cmds: Sender<RemoteCmd>,
    ctx: egui::Context,
}

/// Hands live preview frames to the server from any thread (the screenshot callback).
#[derive(Clone)]
pub struct PreviewSink {
    tx: Arc<watch::Sender<Arc<Vec<u8>>>>,
}

impl PreviewSink {
    /// `rgb` is `PREVIEW_W`×`PREVIEW_H` RGB bytes; unchanged frames are not resent.
    pub fn send(&self, rgb: Vec<u8>) {
        debug_assert_eq!(rgb.len(), PREVIEW_W * PREVIEW_H * 3);
        let mut msg = Vec::with_capacity(rgb.len() + 4);
        msg.extend((PREVIEW_W as u16).to_le_bytes());
        msg.extend((PREVIEW_H as u16).to_le_bytes());
        msg.extend(rgb);
        self.tx.send_if_modified(|cur| {
            if **cur == msg {
                return false;
            }
            *cur = Arc::new(msg);
            true
        });
    }
}

struct Running {
    shutdown: oneshot::Sender<()>,
    port: u16,
}

pub struct RemoteServer {
    rt: tokio::runtime::Runtime,
    running: Option<Running>,
    token: String,
    snap_tx: watch::Sender<String>,
    preview_tx: Arc<watch::Sender<Arc<Vec<u8>>>>,
    preview_clients: Arc<AtomicUsize>,
    last_snapshot: Option<Snapshot>,
    cmd_tx: Sender<RemoteCmd>,
    cmd_rx: Receiver<RemoteCmd>,
    ctx: egui::Context,
    pub preferred_port: u16,
    pub last_error: Option<String>,
}

impl RemoteServer {
    pub fn new(ctx: &egui::Context) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("remote")
            .enable_all()
            .build()
            .expect("không tạo được tokio runtime");
        let (snap_tx, _) = watch::channel(String::from("{}"));
        let (preview_tx, _) = watch::channel(Arc::new(Vec::new()));
        let (cmd_tx, cmd_rx) = channel();
        Self {
            rt,
            running: None,
            token: new_token(),
            snap_tx,
            preview_tx: Arc::new(preview_tx),
            preview_clients: Arc::new(AtomicUsize::new(0)),
            last_snapshot: None,
            cmd_tx,
            cmd_rx,
            ctx: ctx.clone(),
            preferred_port: DEFAULT_PORT,
            last_error: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn start(&mut self) {
        if self.running.is_some() {
            return;
        }
        self.token = new_token();
        let state = AppState {
            token: self.token.clone(),
            snapshot: self.snap_tx.subscribe(),
            preview: self.preview_tx.subscribe(),
            preview_clients: self.preview_clients.clone(),
            cmds: self.cmd_tx.clone(),
            ctx: self.ctx.clone(),
        };
        let app = Router::new()
            .route("/", get(|| async { Html(REMOTE_HTML) }))
            .route("/stage", get(|| async { Html(STAGE_HTML) }))
            .route("/ws", get(ws_handler))
            .with_state(state);

        // Try a few consecutive ports if the default one is busy.
        let base = self.preferred_port;
        let bound = self.rt.block_on(async {
            let mut last_err = None;
            for port in base..base.saturating_add(10) {
                let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
                match tokio::net::TcpListener::bind(addr).await {
                    Ok(l) => return Ok((l, port)),
                    Err(e) => last_err = Some(e),
                }
            }
            Err(last_err.map(|e| e.to_string()).unwrap_or_default())
        });
        match bound {
            Ok((listener, port)) => {
                let (tx, rx) = oneshot::channel::<()>();
                self.rt.spawn(async move {
                    let server = axum::serve(listener, app).with_graceful_shutdown(async {
                        let _ = rx.await;
                    });
                    if let Err(e) = server.await {
                        log::error!("máy chủ điều khiển từ xa dừng: {e}");
                    }
                });
                self.running = Some(Running { shutdown: tx, port });
                log::info!(
                    "điều khiển từ xa: {}",
                    self.remote_url().unwrap_or_default()
                );
                self.last_error = None;
            }
            Err(e) => self.last_error = Some(format!("Không mở được cổng {base}: {e}")),
        }
    }

    pub fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            let _ = r.shutdown.send(());
        }
    }

    /// URL for the phone, including the pairing token.
    pub fn remote_url(&self) -> Option<String> {
        self.base_url().map(|b| format!("{b}/?t={}", self.token))
    }

    pub fn stage_url(&self) -> Option<String> {
        self.base_url()
            .map(|b| format!("{b}/stage?t={}", self.token))
    }

    fn base_url(&self) -> Option<String> {
        let port = self.running.as_ref()?.port;
        let ip = local_ip_address::local_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        Some(format!("http://{ip}:{port}"))
    }

    /// Pushes new state to every connected client (only when it changed).
    pub fn publish(&mut self, snap: Snapshot) {
        if self.last_snapshot.as_ref() == Some(&snap) {
            return;
        }
        if let Ok(json) = serde_json::to_string(&snap) {
            self.snap_tx.send_replace(json);
        }
        self.last_snapshot = Some(snap);
    }

    pub fn poll_commands(&self) -> Vec<RemoteCmd> {
        self.cmd_rx.try_iter().collect()
    }

    /// A phone is showing the live preview, so frames are worth capturing.
    pub fn wants_preview(&self) -> bool {
        self.is_running() && self.preview_clients.load(Ordering::Relaxed) > 0
    }

    /// Phones showing the live preview (the operator's remote, not stage displays).
    pub fn phones(&self) -> usize {
        if self.is_running() {
            self.preview_clients.load(Ordering::Relaxed)
        } else {
            0
        }
    }

    pub fn preview_sink(&self) -> PreviewSink {
        PreviewSink {
            tx: self.preview_tx.clone(),
        }
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn new_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..10].to_string()
}

#[derive(Deserialize)]
struct WsQuery {
    t: Option<String>,
    /// `1` from the phone remote: also send live preview frames.
    #[serde(default)]
    preview: Option<u8>,
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<WsQuery>,
    State(state): State<AppState>,
) -> Response {
    if q.t.as_deref() != Some(state.token.as_str()) {
        return (
            StatusCode::UNAUTHORIZED,
            "Mã ghép nối không đúng — hãy quét lại mã QR.",
        )
            .into_response();
    }
    let preview = q.preview == Some(1);
    ws.on_upgrade(move |socket| client_loop(socket, state, preview))
}

/// Counts a phone that shows the preview for as long as it is connected.
struct PreviewClient(Arc<AtomicUsize>);

impl Drop for PreviewClient {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn client_loop(mut socket: WebSocket, mut state: AppState, preview: bool) {
    let initial = state.snapshot.borrow_and_update().clone();
    if socket.send(Message::Text(initial.into())).await.is_err() {
        return;
    }
    let _counted = preview.then(|| {
        state.preview_clients.fetch_add(1, Ordering::Relaxed);
        state.ctx.request_repaint();
        PreviewClient(state.preview_clients.clone())
    });
    // The first frame goes out as soon as one exists.
    state.preview.mark_changed();
    loop {
        tokio::select! {
            changed = state.snapshot.changed() => {
                if changed.is_err() { break; }
                let json = state.snapshot.borrow_and_update().clone();
                if socket.send(Message::Text(json.into())).await.is_err() { break; }
            }
            changed = state.preview.changed(), if preview => {
                if changed.is_err() { break; }
                let frame = state.preview.borrow_and_update().clone();
                if frame.is_empty() { continue; }
                if socket.send(Message::Binary(frame.to_vec().into())).await.is_err() { break; }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(cmd) = serde_json::from_str::<ClientMsg>(&text).ok().and_then(ClientMsg::into_cmd) {
                            let _ = state.cmds.send(cmd);
                            state.ctx.request_repaint();
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}

/// Shrinks a screenshot to the phone preview: the 16:9 frame in the middle of
/// `area` (in screenshot pixels; the whole image when `None`), `PREVIEW_W`×`PREVIEW_H`
/// RGB, each pixel the average of a 2×2 sample of the source.
pub fn preview_from_screenshot(img: &egui::ColorImage, area: Option<egui::Rect>) -> Vec<u8> {
    let [w, h] = img.resolution();
    let mut out = vec![0u8; PREVIEW_W * PREVIEW_H * 3];
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32));
    let area = area.map_or(full, |a| a.intersect(full));
    if w == 0 || h == 0 || area.width() < 1.0 || area.height() < 1.0 {
        return out;
    }
    let aspect = PREVIEW_W as f32 / PREVIEW_H as f32;
    let (aw, ah) = (area.width(), area.height());
    let (cw, ch) = if aw / ah > aspect {
        (ah * aspect, ah)
    } else {
        (aw, aw / aspect)
    };
    let (x0, y0) = (area.min.x + (aw - cw) / 2.0, area.min.y + (ah - ch) / 2.0);
    let (sx, sy) = (cw / PREVIEW_W as f32, ch / PREVIEW_H as f32);
    let px = img.pixels();
    for oy in 0..PREVIEW_H {
        for ox in 0..PREVIEW_W {
            let mut acc = [0u32; 3];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let x = ((x0 + (ox as f32 + dx) * sx) as usize).min(w - 1);
                let y = ((y0 + (oy as f32 + dy) * sy) as usize).min(h - 1);
                let c = px[y * w + x];
                acc[0] += c.r() as u32;
                acc[1] += c.g() as u32;
                acc[2] += c.b() as u32;
            }
            let o = (oy * PREVIEW_W + ox) * 3;
            for i in 0..3 {
                out[o + i] = (acc[i] / 4) as u8;
            }
        }
    }
    out
}

/// Renders a QR code into an image for the operator window.
pub fn qr_image(data: &str) -> Option<egui::ColorImage> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    let quiet = 4;
    let scale = 8;
    let side = (w + quiet * 2) * scale;
    let mut pixels = vec![egui::Color32::WHITE; side * side];
    for y in 0..w {
        for x in 0..w {
            if colors[y * w + x] == qrcode::Color::Dark {
                for dy in 0..scale {
                    let row = (y + quiet) * scale + dy;
                    let start = row * side + (x + quiet) * scale;
                    pixels[start..start + scale].fill(egui::Color32::BLACK);
                }
            }
        }
    }
    Some(egui::ColorImage::new([side, side], pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_client_commands() {
        let p = |s: &str| {
            serde_json::from_str::<ClientMsg>(s)
                .ok()
                .and_then(ClientMsg::into_cmd)
        };
        assert_eq!(p(r#"{"cmd":"next"}"#), Some(RemoteCmd::Next));
        assert_eq!(p(r#"{"cmd":"goto","index":3}"#), Some(RemoteCmd::Goto(3)));
        assert_eq!(p(r#"{"cmd":"goto"}"#), None);
        assert_eq!(p(r#"{"cmd":"play_pause"}"#), Some(RemoteCmd::PlayPause));
        assert_eq!(p(r#"{"cmd":"stop_music"}"#), Some(RemoteCmd::StopMusic));
        assert_eq!(
            p(r#"{"cmd":"zoom","factor":1.5,"x":0.25,"y":0.5}"#),
            Some(RemoteCmd::Zoom {
                factor: 1.5,
                x: 0.25,
                y: 0.5
            })
        );
        assert_eq!(
            p(r#"{"cmd":"pan","dx":-0.1,"dy":0.05}"#),
            Some(RemoteCmd::Pan { dx: -0.1, dy: 0.05 })
        );
        assert_eq!(p(r#"{"cmd":"zoom_reset"}"#), Some(RemoteCmd::ZoomReset));
        assert_eq!(p(r#"{"cmd":"zoom","factor":0,"x":0.2,"y":0.2}"#), None);
        assert_eq!(p(r#"{"cmd":"zoom","factor":2}"#), None);
        assert_eq!(p(r#"{"cmd":"pan","dx":1e9,"dy":0}"#), None);
        assert_eq!(p(r#"{"cmd":"rm -rf"}"#), None);
    }

    #[test]
    fn preview_takes_the_16_9_frame_out_of_the_window() {
        use egui::{Color32, ColorImage};
        // A 4:3 window: black bars above and below a 16:9 frame, red left half,
        // blue right half.
        let (w, h) = (800usize, 600usize);
        let frame_h = 450;
        let top = (h - frame_h) / 2;
        let mut px = vec![Color32::BLACK; w * h];
        for y in top..top + frame_h {
            for x in 0..w {
                px[y * w + x] = if x < w / 2 {
                    Color32::RED
                } else {
                    Color32::BLUE
                };
            }
        }
        let img = ColorImage::new([w, h], px);
        let rgb = preview_from_screenshot(&img, None);
        assert_eq!(rgb.len(), PREVIEW_W * PREVIEW_H * 3);
        let at = |x: usize, y: usize| {
            let o = (y * PREVIEW_W + x) * 3;
            [rgb[o], rgb[o + 1], rgb[o + 2]]
        };
        assert_eq!(at(0, 0), [255, 0, 0], "không lấy viền đen");
        assert_eq!(at(PREVIEW_W - 1, PREVIEW_H - 1), [0, 0, 255]);
        assert_eq!(at(10, PREVIEW_H / 2), [255, 0, 0]);
    }

    #[test]
    fn preview_can_be_cut_out_of_the_operator_window() {
        use egui::{Color32, ColorImage, Rect, pos2};
        // A green 160×90 live preview at (100, 50) inside a grey operator window.
        let (w, h) = (600usize, 400usize);
        let mut px = vec![Color32::GRAY; w * h];
        for y in 50..140 {
            for x in 100..260 {
                px[y * w + x] = Color32::GREEN;
            }
        }
        let img = ColorImage::new([w, h], px);
        let area = Rect::from_min_max(pos2(100.0, 50.0), pos2(260.0, 140.0));
        let rgb = preview_from_screenshot(&img, Some(area));
        assert!(
            rgb.as_chunks::<3>().0.iter().all(|c| *c == [0, 255, 0]),
            "chỉ lấy khung xem trước"
        );
    }

    #[test]
    fn qr_has_quiet_zone() {
        let img = qr_image("http://192.168.1.2:8787/?t=abc").unwrap();
        assert_eq!(img.resolution()[0], img.resolution()[1]);
        assert_eq!(img.pixels()[0], egui::Color32::WHITE);
    }
}
