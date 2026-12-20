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

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
pub const BUNDLE_ID: &str = "com.genoffice.app";
/// Bundle names on disk: the current one, then the suite's earlier name.
#[cfg(target_os = "macos")]
pub const NAMES: [&str; 2] = ["DT Office", "GenOffice"];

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
