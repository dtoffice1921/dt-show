//! Phone remote and browser stage display on the same Wi-Fi network.
//!
//! - Off until the operator turns it on.
//! - Serves the local network only; nothing is sent to the Internet.
//! - Each start generates a random token embedded in the QR code; WebSockets without it
//!   are refused, so others on the same Wi-Fi cannot take control without the code.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteCmd {
    Next,
    Prev,
    Black,
    Goto(usize),
    PlayPause,
    StopMusic,
}

#[derive(Deserialize)]
struct ClientMsg {
    cmd: String,
    #[serde(default)]
    index: Option<usize>,
}

impl ClientMsg {
    fn into_cmd(self) -> Option<RemoteCmd> {
        Some(match self.cmd.as_str() {
            "next" => RemoteCmd::Next,
            "prev" => RemoteCmd::Prev,
            "black" => RemoteCmd::Black,
            "goto" => RemoteCmd::Goto(self.index?),
            "play_pause" => RemoteCmd::PlayPause,
            "stop_music" => RemoteCmd::StopMusic,
            _ => return None,
        })
    }
}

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
    cmds: Sender<RemoteCmd>,
    ctx: egui::Context,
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
        let (cmd_tx, cmd_rx) = channel();
        Self {
            rt,
            running: None,
            token: new_token(),
            snap_tx,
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
    ws.on_upgrade(move |socket| client_loop(socket, state))
}

async fn client_loop(mut socket: WebSocket, mut state: AppState) {
    let initial = state.snapshot.borrow_and_update().clone();
    if socket.send(Message::Text(initial.into())).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            changed = state.snapshot.changed() => {
                if changed.is_err() { break; }
                let json = state.snapshot.borrow_and_update().clone();
                if socket.send(Message::Text(json.into())).await.is_err() { break; }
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
        assert_eq!(p(r#"{"cmd":"rm -rf"}"#), None);
    }

    #[test]
    fn qr_has_quiet_zone() {
        let img = qr_image("http://192.168.1.2:8787/?t=abc").unwrap();
        assert_eq!(img.resolution()[0], img.resolution()[1]);
        assert_eq!(img.pixels()[0], egui::Color32::WHITE);
    }
}
