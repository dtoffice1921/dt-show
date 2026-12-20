//! "Kiểm tra cập nhật": finds the newest release on GitHub, downloads its DMG and
//! replaces the installed app, then relaunches it on request.
//!
//! - Nothing runs until the operator asks: no background checks, no telemetry. The
//!   requests are a GET of the public releases API and of the release files, with a
//!   generic User-Agent.
//! - HTTP goes through `/usr/bin/curl`, which every Mac has, so no TLS stack is
//!   linked into the app (size budget).
//! - The DMG is checked against the `.sha256` file CI publishes next to it, and
//!   the new app must carry the same bundle identifier as the running one.
//! - When the app cannot replace itself (not in a writable folder, run from the
//!   DMG, a development build), it opens the DMG or the release page instead.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const REPO: &str = "dtoffice1921/dt-show";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Without the leading `v`, e.g. "0.2.0".
    pub version: String,
    pub notes: String,
    /// The release's page on GitHub.
    pub page: String,
    pub dmg: Option<Asset>,
    pub checksum: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    /// No release has been published yet.
    NoRelease,
    Available(Release),
    Downloading {
        version: String,
        done: u64,
        total: u64,
    },
    Installing(String),
    /// The new version replaced the app; it runs after a relaunch.
    Installed {
        version: String,
        app: PathBuf,
    },
    /// The DMG (or release page) was opened for a manual install; the reason is shown.
    Manual(String),
    Failed(String),
}

/// "1.2.3" or "v1.2.3" → (1, 2, 3).
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let core = v.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next().unwrap_or(Some(0))?;
    let patch = parts.next().unwrap_or(Some(0))?;
    Some((major, minor, patch))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Reads the GitHub "latest release" answer.
fn parse_release(json: &str) -> Result<Release, String> {
    #[derive(serde::Deserialize)]
    struct Gh {
        tag_name: String,
        #[serde(default)]
        body: Option<String>,
        html_url: String,
        #[serde(default)]
        assets: Vec<GhAsset>,
    }
    #[derive(serde::Deserialize)]
    struct GhAsset {
        name: String,
        browser_download_url: String,
        #[serde(default)]
        size: u64,
    }
    let gh: Gh = serde_json::from_str(json).map_err(|e| format!("trả lời lạ từ GitHub: {e}"))?;
    let version = gh.tag_name.trim_start_matches('v').to_string();
    let asset = |suffix: &str| {
        gh.assets
            .iter()
            .find(|a| a.name.ends_with(suffix))
            .map(|a| Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size: a.size,
            })
    };
    Ok(Release {
        version,
        notes: gh.body.unwrap_or_default().trim().to_string(),
        page: gh.html_url,
        dmg: asset(".dmg"),
        checksum: asset(".dmg.sha256"),
    })
}

/// Release notes as plain text for the app: markdown emphasis and code marks
/// dropped, wrapped lines of a list item joined, bullets as "•".
pub fn plain_notes(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in md.lines() {
        let clean = line.replace("**", "").replace('`', "");
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            out.push(String::new());
        } else if let Some(item) = trimmed.strip_prefix("- ").or(trimmed.strip_prefix("* ")) {
            out.push(format!("• {item}"));
        } else if line.starts_with(' ') && out.last().is_some_and(|l| !l.is_empty()) {
            let last = out.last_mut().expect("checked");
            last.push(' ');
            last.push_str(trimmed);
        } else {
            out.push(trimmed.to_string());
        }
    }
    out.join("\n").trim().to_string()
}

/// Only GitHub's own hosts serve releases; anything else is refused.
fn trusted(url: &str) -> bool {
    ["https://github.com/", "https://api.github.com/"]
        .iter()
        .any(|p| url.starts_with(p))
}

fn curl() -> Command {
    let bin = if Path::new("/usr/bin/curl").exists() {
        "/usr/bin/curl"
    } else {
        "curl"
    };
    let mut c = Command::new(bin);
    c.args([
        "-fsSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "-A",
    ])
    .arg(format!("DT-Show/{CURRENT}"));
    c
}

fn fetch_text(url: &str) -> Result<String, String> {
    let out = curl()
        .args([
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
        ])
        .arg(url)
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("không chạy được curl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("404") {
            Err("404".into())
        } else {
            Err(format!("không kết nối được GitHub ({})", err.trim()))
        }
    }
}

pub struct Updater {
    status: Arc<Mutex<Status>>,
    ctx: egui::Context,
}

impl Updater {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            status: Arc::default(),
            ctx: ctx.clone(),
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.status(),
            Status::Checking | Status::Downloading { .. } | Status::Installing(_)
        )
    }

    fn run(&self, job: impl FnOnce(&dyn Fn(Status)) + Send + 'static) {
        let status = self.status.clone();
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("update".into())
            .spawn(move || {
                let set = |s: Status| {
                    if let Ok(mut cur) = status.lock() {
                        *cur = s;
                    }
                    ctx.request_repaint();
                };
                job(&set);
            })
            .expect("spawn update thread");
    }

    pub fn check(&self) {
        if self.busy() {
            return;
        }
        self.run(|set| {
            set(Status::Checking);
            let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
            set(match fetch_text(&url).and_then(|j| parse_release(&j)) {
                Ok(r) if is_newer(&r.version, CURRENT) => Status::Available(r),
                Ok(_) => Status::UpToDate,
                Err(e) if e == "404" => Status::NoRelease,
                Err(e) => Status::Failed(e),
            });
        });
    }

    pub fn install(&self, release: Release) {
        if self.busy() {
            return;
        }
        self.run(move |set| {
            set(match install(&release, set) {
                Ok(s) => s,
                Err(e) => Status::Failed(e),
            })
        });
    }
}

/// The running app's bundle (`…/DT Show.app`), if this is a bundled build.
fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

fn install(release: &Release, set: &dyn Fn(Status)) -> Result<Status, String> {
    let Some(dmg) = release.dmg.clone() else {
        open(&release.page);
        return Ok(Status::Manual(
            "Bản phát hành chưa có tệp DMG: đã mở trang tải về.".into(),
        ));
    };
    if !trusted(&dmg.url) {
        return Err("địa chỉ tải không phải của GitHub".into());
    }
    if !cfg!(target_os = "macos") {
        open(&release.page);
        return Ok(Status::Manual(
            "Bản cho máy này cần tải thủ công: đã mở trang tải về.".into(),
        ));
    }
    let dir = std::env::temp_dir().join(format!("dt-show-update-{}", release.version));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(&dmg.name);
    download(&dmg, &file, &release.version, set)?;
    verify_checksum(release, &file)?;

    set(Status::Installing(release.version.clone()));
    let Some(bundle) = running_bundle() else {
        open(&file.to_string_lossy());
        return Ok(Status::Manual(
            "Bản đang chạy không phải ứng dụng đã cài: đã mở DMG, hãy kéo DT Show vào Applications."
                .into(),
        ));
    };
    let parent = bundle.parent().map(Path::to_path_buf).unwrap_or_default();
    let translocated = bundle.to_string_lossy().contains("/AppTranslocation/");
    if translocated || bundle.starts_with("/Volumes") || !writable(&parent) {
        open(&file.to_string_lossy());
        return Ok(Status::Manual(format!(
            "Không ghi được vào {}: đã mở DMG, hãy kéo DT Show mới vào Applications (thay bản cũ).",
            parent.display()
        )));
    }
    replace_bundle(&file, &bundle, &dir)?;
    Ok(Status::Installed {
        version: release.version.clone(),
        app: bundle,
    })
}

fn download(asset: &Asset, to: &Path, version: &str, set: &dyn Fn(Status)) -> Result<(), String> {
    let _ = std::fs::remove_file(to);
    let mut child = curl()
        .args(["--max-time", "1800", "-o"])
        .arg(to)
        .arg(&asset.url)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("không chạy được curl: {e}"))?;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                return Err("tải bản mới bị gián đoạn".into());
            }
            break;
        }
        if last.elapsed() > Duration::from_millis(250) {
            last = Instant::now();
            let done = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0);
            set(Status::Downloading {
                version: version.into(),
                done,
                total: asset.size,
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let got = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0);
    if asset.size > 0 && got != asset.size {
        return Err(format!("tải thiếu ({got} / {} byte)", asset.size));
    }
    Ok(())
}

/// The `.sha256` file holds "<hex>  <name>"; a release without one is refused,
/// since CI always publishes it.
fn verify_checksum(release: &Release, file: &Path) -> Result<(), String> {
    let Some(sum) = &release.checksum else {
        return Err("bản phát hành thiếu tệp kiểm tra .sha256".into());
    };
    if !trusted(&sum.url) {
        return Err("địa chỉ tệp kiểm tra không phải của GitHub".into());
    }
    let expected = fetch_text(&sum.url)?;
    let expected = expected
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    let out = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(file)
        .output()
        .map_err(|e| format!("không kiểm tra được tệp: {e}"))?;
    let actual = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    if expected.len() == 64 && actual == expected {
        Ok(())
    } else {
        Err("tệp tải về không khớp mã kiểm tra, đã huỷ".into())
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(".dt-show-write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

fn bundle_id(app: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Mounts the DMG, copies the app next to the running one and swaps the two.
fn replace_bundle(dmg: &Path, bundle: &Path, work: &Path) -> Result<(), String> {
    let mount = work.join("mnt");
    let _ = std::fs::create_dir_all(&mount);
    let ok = |c: &mut Command| c.status().map(|s| s.success()).unwrap_or(false);
    if !ok(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"])
        .arg(&mount)
        .arg(dmg))
    {
        return Err("không mở được tệp DMG".into());
    }
    let result = (|| {
        let new_app = std::fs::read_dir(&mount)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .ok_or("DMG không có ứng dụng")?;
        if bundle_id(&new_app).is_none() || bundle_id(&new_app) != bundle_id(bundle) {
            return Err("ứng dụng trong DMG không phải DT Show".to_string());
        }
        let parent = bundle.parent().ok_or("không rõ thư mục cài")?;
        let name = bundle.file_name().ok_or("không rõ tên ứng dụng")?;
        let staged = parent.join(format!(".{}.new", name.to_string_lossy()));
        let old = parent.join(format!(".{}.old", name.to_string_lossy()));
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_dir_all(&old);
        // ditto keeps the code signature, permissions and extended attributes.
        if !ok(Command::new("/usr/bin/ditto").arg(&new_app).arg(&staged)) {
            let _ = std::fs::remove_dir_all(&staged);
            return Err("không chép được bản mới".to_string());
        }
        std::fs::rename(bundle, &old).map_err(|e| format!("không thay được bản cũ: {e}"))?;
        if let Err(e) = std::fs::rename(&staged, bundle) {
            let _ = std::fs::rename(&old, bundle);
            return Err(format!("không cài được bản mới: {e}"));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = Command::new("/usr/bin/hdiutil")
        .args(["detach", "-quiet", "-force"])
        .arg(&mount)
        .status();
    result
}

/// Opens a URL or file with the system (browser, Finder).
pub fn open(target: &str) {
    let bin = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    if let Err(e) = Command::new(bin).arg(target).spawn() {
        log::warn!("không mở được {target}: {e}");
    }
}

/// Starts `app` once this process has exited (waits up to 10 minutes, e.g. for
/// the "save changes?" prompt), so the new version runs after quitting.
pub fn relaunch_after_quit(app: &Path) {
    let script = r#"pid=$1; app=$2; i=0
while kill -0 "$pid" 2>/dev/null && [ $i -lt 1200 ]; do sleep 0.5; i=$((i+1)); done
/usr/bin/open "$app""#;
    let spawned = Command::new("/bin/sh")
        .args(["-c", script, "sh"])
        .arg(std::process::id().to_string())
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(e) = spawned {
        log::warn!("không hẹn mở lại được: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert_eq!(parse_version("V0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_version("abc"), None);
        assert!(
            is_newer("v0.10.0", "0.9.9"),
            "so sánh theo số, không theo chữ"
        );
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn github_release_answer_is_read() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/dtoffice1921/dt-show/releases/tag/v0.2.0",
            "body": "  Chiếu PowerPoint có hiệu ứng.\n",
            "assets": [
                {"name": "DT-Show-0.2.0.dmg.sha256", "size": 85,
                 "browser_download_url": "https://github.com/dtoffice1921/dt-show/releases/download/v0.2.0/DT-Show-0.2.0.dmg.sha256"},
                {"name": "DT-Show-0.2.0.dmg", "size": 6600000,
                 "browser_download_url": "https://github.com/dtoffice1921/dt-show/releases/download/v0.2.0/DT-Show-0.2.0.dmg"}
            ]
        }"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.notes, "Chiếu PowerPoint có hiệu ứng.");
        assert_eq!(r.dmg.as_ref().unwrap().name, "DT-Show-0.2.0.dmg");
        assert_eq!(r.dmg.as_ref().unwrap().size, 6_600_000);
        assert_eq!(r.checksum.unwrap().name, "DT-Show-0.2.0.dmg.sha256");
        assert!(trusted(&r.dmg.unwrap().url));
        assert!(!trusted("http://github.com/x"));
        assert!(!trusted("https://github.com.evil.example/x"));
    }

    #[test]
    fn notes_read_as_plain_text() {
        let md = "- Chiếu **PowerPoint** giữ\n  hiệu ứng, phím `B`.\n- Sửa lỗi.\n\nCảm ơn.";
        assert_eq!(
            plain_notes(md),
            "• Chiếu PowerPoint giữ hiệu ứng, phím B.\n• Sửa lỗi.\n\nCảm ơn."
        );
    }

    #[test]
    fn the_running_version_comes_from_cargo() {
        assert!(parse_version(CURRENT).is_some());
    }
}
