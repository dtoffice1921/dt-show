//! DT Office, the owner's own office suite, as DT Show's first converter.
//!
//! DT Office ships a command line, `genoffice`, inside its bundle
//! (`DT Office.app/Contents/Resources/cli/genoffice`). `genoffice convert <file>
//! --to pdf --out <path>` lays the document out in a hidden DT Office process: no
//! window, no AppleScript, no sandbox container and no "Grant Access" prompt, which
//! are what made PowerPoint, Keynote and Word exports fragile. Formats DT Office only
//! imports (`.ppt`, `.odp`, `.doc`, `.odt`, `.ods`) go through its own format first
//! (`.pptx`, `.docx`, `.xlsx`), then to PDF.
//!
//! The JSON contract (`--json`: `{status, message, suggestion?}` on stdout, exit
//! code non-zero on failure) is DT Office's `packages/cli/src/result.ts`.
//!
//! DT Office also plays decks for DT Show (`ShowLink`): its shell listens on a local
//! unix socket published with a per-run token in `control.json` (DT Office's
//! `packages/cli/src/control-protocol.ts`, protocol 2). One JSON line per
//! connection: `present` opens the deck in a show window at DT Show's placement,
//! `show` steps it (`next`, `prev`, `goto`, `black`, `unblack`, `stop`, `state`).
//! The show window opens without taking the front, so DT Show keeps the keys.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const BUNDLE_ID: &str = "com.genoffice.app";
/// Bundle names on disk: the current one ("DTOffice" since DT Office 1.1.2), then
/// the suite's earlier names.
pub const NAMES: [&str; 3] = ["DTOffice", "DT Office", "GenOffice"];

/// DT Office's Electron userData folders, where it publishes `control.json`: the
/// same lists, in the same order, as `PACKAGED_PROFILES` and `DEV_PROFILES` in DT
/// Office's `packages/cli/src/gui.ts`. DT Office keeps using the first of them that
/// has data, so a Mac that ran an older build still has its control file under an
/// older name.
const PROFILES: [&str; 8] = [
    "DTOffice",
    "DT Office",
    "GenOffice",
    "AI Office",
    "DTOffice-Dev",
    "GenOffice-Dev",
    "GenOffice Dev",
    "DT Office-Dev",
];

/// The formats DT Office converts, each with the steps to PDF.
pub fn steps(ext: &str) -> Option<&'static [&'static str]> {
    Some(match ext {
        "pptx" | "docx" | "xlsx" | "xlsm" | "xls" | "csv" | "md" | "html" | "htm" => &["pdf"],
        "ppt" | "odp" => &["pptx", "pdf"],
        "doc" | "odt" => &["docx", "pdf"],
        "ods" => &["xlsx", "pdf"],
        _ => return None,
    })
}

/// The installed DT Office app bundle (macOS).
pub fn app() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        NAMES
            .iter()
            .find_map(|name| crate::platform::app_location(BUNDLE_ID, name))
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// The `genoffice` command line: `DT_SHOW_GENOFFICE` (development), the one inside
/// the installed app, or one linked onto the PATH by DT Office's Settings.
pub fn cli() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("DT_SHOW_GENOFFICE") {
        return Some(p.into());
    }
    if let Some(cli) = app()
        .map(|a| a.join("Contents/Resources/cli/genoffice"))
        .filter(|p| p.is_file())
    {
        return Some(cli);
    }
    let mut dirs = vec![PathBuf::from("/usr/local/bin"), "/opt/homebrew/bin".into()];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.into_iter()
        .map(|d| d.join("genoffice"))
        .find(|p| p.is_file())
}

/// Converts `path` to a new PDF under `work` with the `genoffice` at `cli`.
pub fn convert(cli: &Path, path: &Path, work: &Path) -> Result<PathBuf, String> {
    let ext = crate::model::extension_of(path);
    let steps = steps(&ext).ok_or_else(|| format!("DT Office không mở được tệp .{ext}"))?;
    let mut input = path.to_path_buf();
    let mut between = Vec::new();
    let mut result = Err(String::new());
    for to in steps {
        let out = work.join(format!("dto-{}.{to}", uuid::Uuid::new_v4().simple()));
        result = run(cli, &input, to, &out).map(|_| out.clone());
        if result.is_err() {
            break;
        }
        between.push(out.clone());
        input = out;
    }
    // Keep only the PDF.
    let pdf = result.as_ref().ok().cloned();
    for p in between.iter().filter(|p| Some(*p) != pdf.as_ref()) {
        std::fs::remove_file(p).ok();
    }
    result
}

fn run(cli: &Path, input: &Path, to: &str, out: &Path) -> Result<(), String> {
    let child = Command::new(cli)
        .arg("convert")
        .arg(input)
        .args(["--to", to, "--out"])
        .arg(out)
        .args(["--force", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("không chạy được DT Office: {e}"))?;
    crate::convert::wait(child, "DT Office")?;
    if out.is_file() {
        Ok(())
    } else {
        Err(format!("DT Office không tạo được tệp .{to}"))
    }
}

/// The human part of a `genoffice --json` error: message, then the suggestion.
pub fn json_error(stdout: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(stdout.lines().last()?.trim()).ok()?;
    let message = v.get("message")?.as_str()?.trim();
    if message.is_empty() {
        return None;
    }
    Some(match v.get("suggestion").and_then(|s| s.as_str()) {
        Some(s) if !s.trim().is_empty() => format!("{message} ({})", s.trim()),
        _ => message.to_string(),
    })
}

/// The control protocol that has `present` and `show`.
const SHOW_PROTOCOL: u64 = 2;
/// How long DT Office may take to open a deck and show its first slide.
const PRESENT_TIMEOUT: Duration = Duration::from_secs(60);
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a DT Office launched by DT Show may take to start listening.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(40);

/// `DT_SHOW_DTOFFICE_CONTROL=<control.json>`: drive a DT Office that is already
/// running (a development build), on any platform, without launching one.
fn dev_control() -> Option<PathBuf> {
    std::env::var_os("DT_SHOW_DTOFFICE_CONTROL").map(PathBuf::from)
}

/// The first DT Office command line with control protocol 2 (`present`, `show`).
const PRESENT_CLI: (u64, u64, u64) = (0, 11, 0);

/// Whether DT Office can play decks here: an installed DT Office new enough to
/// take `present` (its bundled CLI's version), or a development build named by
/// `DT_SHOW_DTOFFICE_CONTROL`. An older DT Office leaves decks to PowerPoint and
/// Keynote instead of failing on every start.
pub fn can_present() -> bool {
    if dev_control().is_some() {
        return true;
    }
    // asked every frame by the inspector: look at the disk every few seconds
    static SEEN: std::sync::Mutex<Option<(Instant, bool)>> = std::sync::Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else {
        return false;
    };
    if let Some((at, ok)) = *seen
        && at.elapsed() < Duration::from_secs(5)
    {
        return ok;
    }
    let ok = app().is_some_and(|a| presents(&a));
    *seen = Some((Instant::now(), ok));
    ok
}

fn presents(app: &Path) -> bool {
    let manifest = app.join("Contents/Resources/cli/package.json");
    let version = std::fs::read_to_string(&manifest)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("version")?.as_str().map(str::to_owned));
    cli_presents(version.as_deref())
}

fn cli_presents(version: Option<&str>) -> bool {
    version
        .and_then(crate::update::parse_version)
        .is_some_and(|v| v >= PRESENT_CLI)
}

/// Where DT Office publishes `control.json`: its Electron userData folder (one of
/// `PROFILES`), where DT Office's own CLI looks for it too
/// (`packages/cli/src/gui.ts`).
fn control_files() -> Vec<PathBuf> {
    if let Some(file) = dev_control() {
        return vec![file];
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
    };
    PROFILES
        .iter()
        .map(|d| base.join(d).join("control.json"))
        .collect()
}

#[derive(serde::Deserialize)]
struct Endpoint {
    #[serde(default)]
    protocol: u64,
    endpoint: String,
    token: String,
}

/// The first published endpoint that accepts a connection (a crashed DT Office
/// leaves its file behind; nothing listens there).
#[cfg(unix)]
fn reachable() -> Option<(Endpoint, std::os::unix::net::UnixStream)> {
    control_files().into_iter().find_map(|file| {
        let text = std::fs::read_to_string(file).ok()?;
        let ep: Endpoint = serde_json::from_str(&text).ok()?;
        let stream = std::os::unix::net::UnixStream::connect(&ep.endpoint).ok()?;
        Some((ep, stream))
    })
}

/// One request on a fresh connection. `start`: launch DT Office first if it is
/// not running (`present` only: a step or a poll never brings it back after the
/// user quit it). `Ok` holds the reply's `result`.
#[cfg(unix)]
fn request(
    req: serde_json::Value,
    timeout: Duration,
    start: bool,
) -> Result<serde_json::Value, String> {
    use std::io::{Read, Write};
    let (ep, mut stream) = match reachable() {
        Some(found) => found,
        None if !start => return Ok(serde_json::json!({ "active": false })),
        None => {
            launch()?;
            let until = Instant::now() + LAUNCH_TIMEOUT;
            loop {
                if let Some(found) = reachable() {
                    break found;
                }
                if Instant::now() > until {
                    return Err("DT Office không mở được kênh điều khiển".into());
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    };
    if ep.protocol < SHOW_PROTOCOL {
        return Err("bản DT Office này chưa chiếu được cho DT Show: hãy cập nhật DT Office".into());
    }
    stream.set_read_timeout(Some(timeout)).ok();
    stream.set_write_timeout(Some(STEP_TIMEOUT)).ok();
    let line = serde_json::json!({ "token": ep.token, "request": req }).to_string() + "\n";
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("không gửi được lệnh cho DT Office: {e}"))?;
    let mut reply = String::new();
    stream
        .read_to_string(&mut reply)
        .map_err(|e| format!("DT Office không trả lời: {e}"))?;
    parse_reply(&reply)
}

#[cfg(not(unix))]
fn request(
    _req: serde_json::Value,
    _timeout: Duration,
    _start: bool,
) -> Result<serde_json::Value, String> {
    Err("DT Office chỉ điều khiển được trên macOS".into())
}

fn parse_reply(reply: &str) -> Result<serde_json::Value, String> {
    if reply.trim().is_empty() {
        // DT Office closes the connection on a command it does not know
        return Err("DT Office không nhận lệnh: hãy cập nhật DT Office".into());
    }
    let v: serde_json::Value =
        serde_json::from_str(reply.trim()).map_err(|_| "DT Office trả lời lạ".to_string())?;
    if v.get("ok").and_then(|o| o.as_bool()) == Some(true) {
        return Ok(v.get("result").cloned().unwrap_or_default());
    }
    let message = v
        .pointer("/error/message")
        .and_then(|m| m.as_str())
        .unwrap_or("lỗi không rõ");
    Err(format!("DT Office: {message}"))
}

/// Starts DT Office in the background (`open -g`: it does not take the front).
fn launch() -> Result<(), String> {
    if dev_control().is_some() {
        return Err("DT Office (bản phát triển) chưa chạy".into());
    }
    let app = app().ok_or_else(|| "Máy chưa cài DT Office".to_string())?;
    log::info!("mở DT Office để chiếu: {}", app.display());
    let status = Command::new("/usr/bin/open")
        .arg("-g")
        .arg("-a")
        .arg(&app)
        .status()
        .map_err(|e| format!("không mở được DT Office: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("không mở được DT Office".into())
    }
}

/// A `show` state as a line of DT Show's poll: `playing <1-based slide>`, `done`
/// on DT Office's end screen, `stopped` when no show runs.
fn poll_line(state: &serde_json::Value) -> String {
    if state.get("active").and_then(|a| a.as_bool()) != Some(true) {
        return "stopped".into();
    }
    if state.get("ended").and_then(|e| e.as_bool()) == Some(true) {
        return "done".into();
    }
    let slide = state.get("slide").and_then(|s| s.as_u64()).unwrap_or(0);
    format!("playing {}", slide + 1)
}

/// What `slideshow.rs` asks of DT Office: the counterparts of its AppleScripts.
pub enum Step<'a> {
    /// Remember the deck; DT Office opens it with `present`.
    Open(&'a str),
    /// Play from a 1-based slide over x, y, width, height: a window there when
    /// `window`, else full screen on the display holding it.
    Run {
        slide: usize,
        rect: [f32; 4],
        window: bool,
    },
    Next,
    Prev,
    Stop,
    Poll,
}

/// Plays decks in DT Office for `slideshow.rs`.
#[derive(Default)]
pub struct ShowLink {
    /// The deck being played, sent with every step.
    path: Option<String>,
}

impl ShowLink {
    pub fn run(&mut self, step: Step) -> Result<String, String> {
        let show = |path: &str, action: &str| serde_json::json!({ "cmd": "show", "path": path, "action": action });
        match step {
            Step::Open(path) => {
                self.path = Some(path.to_string());
                // name, opened, launched: DT Office keeps its tab, nothing to close
                Ok(format!("{path}\nfalse\nfalse"))
            }
            Step::Run {
                slide,
                rect: [x, y, width, height],
                window,
            } => {
                let path = self.path.clone().ok_or("chưa mở bài")?;
                let req = serde_json::json!({
                    "cmd": "present",
                    "path": path,
                    "slide": slide.saturating_sub(1),
                    "placement": {
                        "mode": if window { "window" } else { "screen" },
                        "x": x, "y": y, "width": width, "height": height,
                    },
                });
                request(req, PRESENT_TIMEOUT, true).map(|_| String::new())
            }
            Step::Next | Step::Prev | Step::Stop => {
                let Some(path) = self.path.as_deref() else {
                    return Ok(String::new());
                };
                let action = match step {
                    Step::Next => "next",
                    Step::Prev => "prev",
                    _ => "stop",
                };
                request(show(path, action), STEP_TIMEOUT, false).map(|_| String::new())
            }
            Step::Poll => {
                let Some(path) = self.path.as_deref() else {
                    return Ok("stopped".into());
                };
                request(show(path, "state"), STEP_TIMEOUT, false).map(|s| poll_line(&s))
            }
        }
    }
}

/// Opens `path` in DT Office for editing (macOS).
pub fn open_for_editing(path: &Path) -> Result<(), String> {
    let app = app().ok_or_else(|| "Máy chưa cài DT Office".to_string())?;
    Command::new("/usr/bin/open")
        .arg("-a")
        .arg(app)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("không mở được DT Office: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_go_through_dt_office_formats() {
        assert_eq!(steps("pptx"), Some(&["pdf"][..]));
        assert_eq!(steps("ppt"), Some(&["pptx", "pdf"][..]));
        assert_eq!(steps("odt"), Some(&["docx", "pdf"][..]));
        assert_eq!(steps("ods"), Some(&["xlsx", "pdf"][..]));
        assert_eq!(steps("key"), None);
        assert_eq!(steps("txt"), None);
    }

    #[test]
    fn finds_the_control_file_of_every_dt_office_name() {
        let names: Vec<String> = control_files()
            .iter()
            .filter_map(|f| Some(f.parent()?.file_name()?.to_string_lossy().into_owned()))
            .collect();
        if dev_control().is_none() && std::env::var_os("HOME").is_some() {
            for name in ["DTOffice", "DT Office", "GenOffice", "DTOffice-Dev"] {
                assert!(names.iter().any(|n| n == name), "thiếu thư mục {name}");
            }
            assert_eq!(names[0], "DTOffice", "tên hiện tại được thử trước");
        }
    }

    #[test]
    fn only_a_new_enough_dt_office_plays_decks() {
        assert!(cli_presents(Some("0.11.0")));
        assert!(cli_presents(Some("1.2.3")));
        assert!(!cli_presents(Some("0.10.0")));
        assert!(!cli_presents(None));
    }

    #[test]
    fn show_replies_become_poll_lines() {
        let ok = |r: &str| parse_reply(r).map(|s| poll_line(&s));
        assert_eq!(
            ok(r#"{"ok":true,"result":{"active":true,"slide":2,"count":5,"ended":false}}"#),
            Ok("playing 3".into())
        );
        assert_eq!(
            ok(r#"{"ok":true,"result":{"active":true,"slide":4,"ended":true}}"#),
            Ok("done".into())
        );
        assert_eq!(
            ok(r#"{"ok":true,"result":{"active":false}}"#),
            Ok("stopped".into())
        );
        assert_eq!(
            ok(r#"{"ok":false,"error":{"reason":"unsupported","message":"only presentations"}}"#),
            Err("DT Office: only presentations".into())
        );
        assert!(ok("").unwrap_err().contains("cập nhật DT Office"));
    }

    #[test]
    fn reads_the_json_error() {
        let out = r#"{"status":"error","code":4,"error":"app_unavailable","message":"GenOffice app not found","suggestion":"install the app"}"#;
        assert_eq!(
            json_error(out).as_deref(),
            Some("GenOffice app not found (install the app)")
        );
        assert_eq!(json_error("not json"), None);
    }

    /// A fake `genoffice` that records its calls and writes the output it is asked for.
    #[cfg(unix)]
    #[test]
    fn converts_in_two_steps_and_keeps_only_the_pdf() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dtshow-dto-{}", uuid::Uuid::new_v4()));
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let log = dir.join("calls.txt");
        let cli = dir.join("genoffice");
        std::fs::write(
            &cli,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\n\
                 case \"$2\" in *broken*) echo '{{\"status\":\"error\",\"message\":\"bad file\"}}'; exit 3;; esac\n\
                 echo made > \"$6\"\necho '{{\"status\":\"ok\"}}'\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        let deck = dir.join("bài cũ.ppt");
        std::fs::write(&deck, "x").unwrap();

        let pdf = convert(&cli, &deck, &work).unwrap();
        assert_eq!(extension_of_path(&pdf), "pdf");
        let calls = std::fs::read_to_string(&log).unwrap();
        let calls: Vec<_> = calls.lines().collect();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].starts_with(&format!("convert {} --to pptx --out", deck.display())));
        assert!(calls[1].contains(".pptx --to pdf --out"));
        assert!(calls[1].ends_with("--force --json"));
        let left: Vec<_> = std::fs::read_dir(&work).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "the .pptx in between is removed");

        let broken = dir.join("broken.docx");
        std::fs::write(&broken, "x").unwrap();
        assert_eq!(
            convert(&cli, &broken, &work),
            Err("DT Office: bad file".into())
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Against a real DT Office: `DT_SHOW_GENOFFICE=<genoffice> DT_SHOW_DTO_FILE=<file>
    /// cargo test real_genoffice -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_genoffice() {
        let cli = cli().expect("DT_SHOW_GENOFFICE");
        let file = PathBuf::from(std::env::var_os("DT_SHOW_DTO_FILE").expect("DT_SHOW_DTO_FILE"));
        let work = std::env::temp_dir().join(format!("dtshow-real-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work).unwrap();
        match convert(&cli, &file, &work) {
            Ok(pdf) => {
                let pages = crate::codec::PdfFile::open(&pdf).unwrap().page_count();
                eprintln!("PDF {} ({pages} trang)", pdf.display());
                assert!(pages >= 1);
            }
            Err(e) => panic!("{e}"),
        }
    }

    fn extension_of_path(p: &Path) -> String {
        crate::model::extension_of(p)
    }
}
