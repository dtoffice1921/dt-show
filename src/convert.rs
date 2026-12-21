//! Converts presentations, text documents and spreadsheets to PDF, so they show and
//! step like any PDF.
//!
//! - DT Office (`dtoffice.rs`), when installed: headless, no prompts.
//! - macOS: whichever is installed of Microsoft PowerPoint, Word or Excel, Keynote,
//!   Pages or Numbers (Apple's free apps), through AppleScript, or LibreOffice. The
//!   Mac's default app for the file goes first. Nothing ships in the app.
//! - Linux development builds: LibreOffice.
//!
//! Converting can take seconds, so it runs on its own thread (`media.rs`). Results are
//! cached by path, size and modification time, so a show opens fast the second time.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::model::{DocKind, document_kind, extension_of};

/// Longest a single conversion may take before it is given up.
const TIMEOUT: Duration = Duration::from_secs(300);

/// Whether a path shown by a PDF item must be converted first.
pub fn needs_conversion(path: &Path) -> bool {
    document_kind(&extension_of(path)).is_some()
}

/// Returns a PDF for `path`: the cached copy, or a new conversion.
pub fn to_pdf(path: &Path) -> Result<PathBuf, String> {
    let kind =
        document_kind(&extension_of(path)).ok_or_else(|| "không phải tài liệu".to_string())?;
    let meta = std::fs::metadata(path).map_err(|_| "không tìm thấy tệp".to_string())?;
    let dir = cache_dir()?;
    let cached = dir.join(format!("{:016x}.pdf", cache_key(path, &meta)));
    if cached.is_file() {
        return Ok(cached);
    }
    let mut errors = Vec::new();
    for converter in converters(path, kind) {
        match converter.run(path, &dir) {
            Ok(pdf) => {
                move_file(&pdf, &cached)?;
                return Ok(cached);
            }
            Err(e) => {
                log::warn!(
                    "{} không chuyển được {}: {e}",
                    converter.name(),
                    path.display()
                );
                errors.push(e);
            }
        }
    }
    Err(if errors.is_empty() {
        missing_app_message(kind, &extension_of(path))
    } else {
        errors.join("\n")
    })
}

fn missing_app_message(kind: DocKind, ext: &str) -> String {
    if cfg!(target_os = "macos") {
        let apps = match kind {
            DocKind::Slides => "DT Office, PowerPoint, Keynote",
            DocKind::Text => "DT Office, Word, Pages",
            DocKind::Sheet => "DT Office, Excel, Numbers",
        };
        format!(
            "Cần {apps} hoặc LibreOffice để mở tệp .{ext}. \
             Hoặc xuất tệp sang PDF rồi thêm tệp PDF."
        )
    } else {
        format!("Cần cài LibreOffice để mở tệp .{ext}.")
    }
}

/// An app that opens a document and exports it as PDF through AppleScript.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MacApp {
    /// Short name for messages.
    name: &'static str,
    /// Name on disk and in AppleScript (`tell application "…"`).
    app: &'static str,
    bundle: &'static str,
    family: Family,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    IWork,
    PowerPoint,
    Word,
    Excel,
}

/// The apps that can convert a kind of document, best first.
#[cfg(target_os = "macos")]
fn mac_apps(kind: DocKind) -> [MacApp; 2] {
    let ms = |name, app, bundle, family| MacApp {
        name,
        app,
        bundle,
        family,
    };
    let iwork = |name, bundle| MacApp {
        name,
        app: name,
        bundle,
        family: Family::IWork,
    };
    match kind {
        DocKind::Slides => [
            ms(
                "PowerPoint",
                "Microsoft PowerPoint",
                "com.microsoft.Powerpoint",
                Family::PowerPoint,
            ),
            iwork("Keynote", "com.apple.iWork.Keynote"),
        ],
        DocKind::Text => [
            ms("Word", "Microsoft Word", "com.microsoft.Word", Family::Word),
            iwork("Pages", "com.apple.iWork.Pages"),
        ],
        DocKind::Sheet => [
            ms(
                "Excel",
                "Microsoft Excel",
                "com.microsoft.Excel",
                Family::Excel,
            ),
            iwork("Numbers", "com.apple.iWork.Numbers"),
        ],
    }
}

/// One way to turn a document into a PDF.
enum Converter {
    DtOffice(PathBuf),
    #[cfg(target_os = "macos")]
    Mac(MacApp),
    LibreOffice(PathBuf),
}

impl Converter {
    fn name(&self) -> &str {
        match self {
            Converter::DtOffice(_) => "DT Office",
            #[cfg(target_os = "macos")]
            Converter::Mac(app) => app.name,
            Converter::LibreOffice(_) => "LibreOffice",
        }
    }

    /// Converts `path` into a new PDF somewhere under `work` and returns its path.
    fn run(&self, path: &Path, work: &Path) -> Result<PathBuf, String> {
        match self {
            Converter::DtOffice(cli) => crate::dtoffice::convert(cli, path, work),
            #[cfg(target_os = "macos")]
            Converter::Mac(app) => mac_export(*app, path, work),
            Converter::LibreOffice(soffice) => libreoffice_export(soffice, path, work),
        }
    }
}

fn converters(path: &Path, kind: DocKind) -> Vec<Converter> {
    let mut list = Vec::new();
    // DT Office first: it converts headless, without AppleScript or sandbox prompts.
    if crate::dtoffice::steps(&extension_of(path)).is_some()
        && let Some(cli) = crate::dtoffice::cli()
    {
        list.push(Converter::DtOffice(cli));
    }
    #[cfg(target_os = "macos")]
    {
        let mut apps = mac_apps(kind).to_vec();
        // The app the user opens this kind of file with goes first.
        apps.sort_by_key(|a| !crate::platform::is_default_app(path, a.bundle, a.app));
        list.extend(
            apps.into_iter()
                .filter(|a| crate::platform::app_installed(a.bundle, a.app))
                .map(Converter::Mac),
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (path, kind);
    if let Some(soffice) = find_libreoffice() {
        list.push(Converter::LibreOffice(soffice));
    }
    list
}

fn find_libreoffice() -> Option<PathBuf> {
    let fixed = [
        "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        "/usr/bin/soffice",
        "/usr/local/bin/soffice",
        "/opt/homebrew/bin/soffice",
        "/usr/bin/libreoffice",
        "/snap/bin/libreoffice",
    ];
    if let Some(p) = fixed.iter().map(PathBuf::from).find(|p| p.is_file()) {
        return Some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|d| [d.join("soffice"), d.join("libreoffice")])
        .find(|p| p.is_file())
}

fn libreoffice_export(soffice: &Path, path: &Path, work: &Path) -> Result<PathBuf, String> {
    let out = work.join(format!("lo-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    // A profile of our own: conversion works even while the user has LibreOffice open.
    let profile = work.join("libreoffice-profile");
    let profile_url = format!("file://{}", profile.display());
    let child = Command::new(soffice)
        .arg(format!("-env:UserInstallation={profile_url}"))
        .args(["--headless", "--norestore", "--nolockcheck"])
        .args(["--convert-to", "pdf", "--outdir"])
        .arg(&out)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("không chạy được LibreOffice: {e}"))?;
    let result = wait(child, "LibreOffice");
    let pdf = std::fs::read_dir(&out)
        .ok()
        .and_then(|entries| {
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .find(|p| extension_of(p) == "pdf")
        })
        .ok_or_else(|| match &result {
            Err(e) => e.clone(),
            Ok(_) => "LibreOffice không tạo được PDF".to_string(),
        });
    let pdf = pdf.and_then(|p| {
        let target = work.join(format!("{}.pdf", uuid::Uuid::new_v4().simple()));
        move_file(&p, &target).map(|_| target)
    });
    std::fs::remove_dir_all(&out).ok();
    pdf
}

/// Opens the document in the app and exports it as PDF.
///
/// The apps are sandboxed. First they write straight into DT Show's cache folder:
/// iWork gets the folder with the file reference in the Apple event; Microsoft's
/// apps ask once to "Grant Access" to it. If that leaves no file, they write into
/// their own container, which they can always do, and DT Show copies the PDF out.
/// macOS may refuse that copy (data of other apps), hence the order.
#[cfg(target_os = "macos")]
fn mac_export(app: MacApp, path: &Path, work: &Path) -> Result<PathBuf, String> {
    let fresh = |dir: &Path| dir.join(format!("dtshow-{}.pdf", uuid::Uuid::new_v4().simple()));
    let direct = fresh(work);
    let first = run_export(app, path, &direct);
    if direct.is_file() {
        return Ok(direct);
    }
    log::info!(
        "{} không ghi được vào bộ nhớ đệm: {first:?}; thử thư mục riêng của ứng dụng",
        app.name
    );
    let container = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join("Library/Containers").join(app.bundle).join("Data"))
        .and_then(|d| {
            [d.join("tmp"), d.join("Library/Caches"), d]
                .into_iter()
                .find(|d| d.is_dir())
        });
    let Some(dir) = container else {
        return Err(explain(app, first));
    };
    let out = fresh(&dir);
    let second = run_export(app, path, &out);
    if !out.is_file() {
        return Err(explain(app, second));
    }
    let copy = fresh(work);
    match std::fs::copy(&out, &copy) {
        Ok(_) => {
            std::fs::remove_file(&out).ok();
            Ok(copy)
        }
        Err(e) if e.raw_os_error() == Some(1) => {
            std::fs::remove_file(&out).ok();
            Err(format!(
                "macOS không cho DT Show đọc tệp PDF do {0} xuất. Lần sau {0} hỏi quyền truy \
                 cập thư mục thì bấm Cho phép (Grant Access); hoặc bật DT Show trong Cài đặt hệ \
                 thống › Quyền riêng tư & Bảo mật › Truy cập toàn bộ ổ đĩa. Rồi bấm ⟳ để thử lại.",
                app.name
            ))
        }
        Err(e) => Err(format!("không đọc được PDF do {} xuất: {e}", app.name)),
    }
}

#[cfg(target_os = "macos")]
fn run_export(app: MacApp, path: &Path, out: &Path) -> Result<(), String> {
    let child = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(export_script(app))
        .arg(path)
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("không chạy được osascript: {e}"))?;
    wait(child, app.name).map(|_| ())
}

#[cfg(target_os = "macos")]
fn explain(app: MacApp, result: Result<(), String>) -> String {
    match result {
        // -1743: the user has not allowed DT Show to control the app.
        Err(e) if e.contains("-1743") => format!(
            "Hãy cho phép DT Show điều khiển {}: Cài đặt hệ thống › Quyền riêng tư & Bảo mật › Tự động hoá.",
            app.name
        ),
        Err(e) => e,
        Ok(()) => format!("{} không xuất được PDF", app.name),
    }
}

/// The export script. Paths travel as arguments, so no quoting is needed. The app
/// is quit again if the conversion launched it. Microsoft's apps take the output
/// as an HFS path string. Apps are addressed by name, which works whatever their
/// bundle identifier.
#[cfg(target_os = "macos")]
fn export_script(app: MacApp) -> String {
    let (docs, open, save) = match app.family {
        Family::IWork => (
            "documents",
            "set doc to open inFile",
            "export doc to outFile as PDF",
        ),
        Family::PowerPoint => (
            "presentations",
            "open inFile
            set doc to active presentation",
            "save doc in (outFile as text) as save as PDF",
        ),
        Family::Word => (
            "documents",
            "open inFile
            set doc to active document",
            "save as doc file name (outFile as text) file format format PDF",
        ),
        Family::Excel => (
            "workbooks",
            "open inFile
            set doc to active workbook",
            "save as doc filename (outFile as text) file format PDF file format",
        ),
    };
    // Only a document this script opened is closed: one the user already had open
    // (maybe with unsaved changes) stays. A failed export still cleans up, so a
    // second attempt starts afresh.
    format!(
        r#"on run argv
    set inFile to POSIX file (item 1 of argv)
    set outFile to POSIX file (item 2 of argv)
    set wasRunning to application "{app}" is running
    with timeout of 280 seconds
        tell application "{app}"
            set countBefore to count of {docs}
            {open}
            set opened to (count of {docs}) > countBefore
            try
                {save}
            on error msg number num
                if opened then close doc saving no
                if not wasRunning then quit
                error msg number num
            end try
            if opened then close doc saving no
            if not wasRunning then quit
        end tell
    end timeout
end run"#,
        app = app.app
    )
}

/// Waits for a converter, killing it after `TIMEOUT`. Returns what it printed on
/// stdout, or the error: a `genoffice --json` message, else stderr. Both pipes are
/// drained on threads, so a chatty converter cannot block on a full pipe.
pub(crate) fn wait(mut child: Child, name: &str) -> Result<String, String> {
    fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut p) = pipe {
                let mut bytes = Vec::new();
                p.read_to_end(&mut bytes).ok();
                text = String::from_utf8_lossy(&bytes).into_owned();
            }
            text
        })
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() > TIMEOUT => {
                child.kill().ok();
                child.wait().ok();
                return Err(format!("{name} chuyển đổi quá lâu"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();
    if status.success() {
        return Ok(out);
    }
    let err = crate::dtoffice::json_error(&out).unwrap_or_else(|| err.trim().to_string());
    Err(if err.is_empty() {
        format!("{name} báo lỗi")
    } else {
        format!("{name}: {err}")
    })
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to).map_err(|e| format!("không lưu được PDF: {e}"))?;
    std::fs::remove_file(from).ok();
    Ok(())
}

fn cache_key(path: &Path, meta: &std::fs::Metadata) -> u64 {
    use std::hash::{Hash, Hasher};
    // Deterministic for a given build, which is all a cache needs.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .hash(&mut h);
    h.finish()
}

/// `~/Library/Caches/DT Show/documents` on macOS, `$XDG_CACHE_HOME/dt-show/documents`
/// (or `~/.cache/…`) elsewhere.
fn cache_dir() -> Result<PathBuf, String> {
    let base = if let Some(dir) = std::env::var_os("DT_SHOW_CACHE_DIR") {
        PathBuf::from(dir)
    } else {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if cfg!(target_os = "macos") {
            home.map(|h| h.join("Library/Caches/DT Show"))
        } else {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .or_else(|| home.map(|h| h.join(".cache")))
                .map(|c| c.join("dt-show"))
        }
        .unwrap_or_else(|| std::env::temp_dir().join("dt-show"))
    };
    let dir = base.join("documents");
    std::fs::create_dir_all(&dir).map_err(|e| format!("không tạo được thư mục tạm: {e}"))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AppleScript compiles a whole script before running it, so one reserved word
    /// used as a variable (`before`, in 0.6.0 and earlier) fails every export. Only
    /// the apps on this Mac are checked: their terms come from their dictionaries.
    #[cfg(target_os = "macos")]
    #[test]
    fn export_scripts_compile() {
        for app in [DocKind::Slides, DocKind::Text, DocKind::Sheet]
            .into_iter()
            .flat_map(mac_apps)
        {
            let script = export_script(app);
            assert!(!script.contains("set before "), "{}", app.name);
            if !crate::platform::app_installed(app.bundle, app.app) {
                continue;
            }
            let out =
                std::env::temp_dir().join(format!("dtshow-{}.scpt", uuid::Uuid::new_v4().simple()));
            let run = Command::new("/usr/bin/osacompile")
                .arg("-o")
                .arg(&out)
                .arg("-e")
                .arg(&script)
                .output()
                .unwrap();
            std::fs::remove_file(&out).ok();
            assert!(
                run.status.success(),
                "{}: {}",
                app.name,
                String::from_utf8_lossy(&run.stderr)
            );
            eprintln!("{} ok", app.name);
        }
    }

    #[test]
    fn only_documents_need_conversion() {
        assert!(needs_conversion(Path::new("a/Slide.pptx")));
        assert!(needs_conversion(Path::new("a/b.KEY")));
        assert!(needs_conversion(Path::new("a/b.docx")));
        assert!(!needs_conversion(Path::new("a/b.pdf")));
        assert!(!needs_conversion(Path::new("a/b.png")));
        assert!(to_pdf(Path::new("/khong/co/tep.docx")).is_err());
    }

    /// Runs where LibreOffice is installed (developer machines); skipped elsewhere.
    #[test]
    fn converts_text_and_spreadsheet_with_libreoffice() {
        if find_libreoffice().is_none() || cfg!(target_os = "macos") {
            eprintln!("bỏ qua: không có LibreOffice");
            return;
        }
        let dir = std::env::temp_dir().join(format!("dtshow-conv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: tests in this module are the only users of the variable.
        unsafe { std::env::set_var("DT_SHOW_CACHE_DIR", dir.join("cache")) };
        let txt = dir.join("ghi chú.txt");
        std::fs::write(&txt, "Xin chào\n\nTrang một.").unwrap();
        let csv = dir.join("bảng.csv");
        std::fs::write(&csv, "Tên,Điểm\nAn,9\nBình,8\n").unwrap();
        for doc in [&txt, &csv] {
            let started = Instant::now();
            let pdf = to_pdf(doc).unwrap_or_else(|e| panic!("{}: {e}", doc.display()));
            let first = started.elapsed();
            let pages = crate::codec::PdfFile::open(&pdf).unwrap().page_count();
            assert!(pages >= 1);
            // The second call is served from the cache.
            let started = Instant::now();
            assert_eq!(to_pdf(doc).unwrap(), pdf);
            assert!(started.elapsed() < first / 4, "lần hai phải lấy từ bộ đệm");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
