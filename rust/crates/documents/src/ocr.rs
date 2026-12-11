//! OCR through external `tesseract` / `pdftoppm` binaries (no shell, temp files, timeout).

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::sniff::IMAGE_KINDS;
use crate::text::ws;

/// Most PDF pages rendered for OCR.
pub const MAX_OCR_PAGES: u32 = 20;
/// Time limit for one external command.
pub const OCR_TIMEOUT: Duration = Duration::from_secs(180);

/// Locate an executable on `PATH` (honouring `PATHEXT` on Windows).
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let suffixes: Vec<String> = if cfg!(windows) {
        let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into());
        std::iter::once(String::new())
            .chain(
                exts.split(';')
                    .filter(|e| !e.is_empty())
                    .map(str::to_lowercase),
            )
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        for suffix in &suffixes {
            let candidate = dir.join(format!("{name}{suffix}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

enum RunError {
    Timeout,
    Io(String),
}

struct Done {
    ok: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run(exe: &Path, args: &[OsString], timeout: Duration) -> Result<Done, RunError> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| RunError::Io(e.to_string()))?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out_reader = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err_reader = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_reader.join();
                let _ = err_reader.join();
                return Err(RunError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(RunError::Io(e.to_string())),
        }
    };
    Ok(Done {
        ok: status.success(),
        stdout: out_reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
    })
}

fn clip(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.trim().chars().take(200).collect()
}

fn tesseract(exe: &Path, input: &Path, lang: &str) -> Result<String, String> {
    let args = [
        input.as_os_str().to_owned(),
        "stdout".into(),
        "-l".into(),
        lang.into(),
    ];
    match run(exe, &args, OCR_TIMEOUT) {
        Ok(d) if d.ok => Ok(String::from_utf8_lossy(&d.stdout).into_owned()),
        Ok(d) => {
            let msg = clip(&d.stderr);
            Err(if msg.is_empty() {
                "tesseract failed".into()
            } else {
                msg
            })
        }
        Err(RunError::Timeout) => Err("\u{0}timeout".into()),
        Err(RunError::Io(e)) => Err(e),
    }
}

/// OCR an image or PDF with `tesseract` (and `pdftoppm` for PDFs), looking tools up with `finder`.
/// Returns `Ok((text, method))` or `Err(reason)`.
pub fn ocr_with(
    content: &[u8],
    kind: &str,
    lang: &str,
    finder: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<(String, &'static str), String> {
    let is_pdf = kind == "pdf";
    if !is_pdf && !IMAGE_KINDS.contains(&kind) {
        return Err(format!("ocr not supported for {kind}"));
    }
    let tess = finder("tesseract").ok_or_else(|| "tesseract not installed".to_string())?;
    let ppm = if is_pdf {
        Some(finder("pdftoppm").ok_or_else(|| "pdftoppm not installed".to_string())?)
    } else {
        None
    };
    let timed = |e: String| {
        if e == "\u{0}timeout" {
            "ocr timed out".to_string()
        } else {
            format!("ocr failed: {e}")
        }
    };
    let tmp = tempfile::tempdir().map_err(|e| format!("ocr failed: {e}"))?;
    let ext = match kind {
        "pdf" => "pdf",
        "jpeg" => "jpg",
        other => other,
    };
    let source = tmp.path().join(format!("input.{ext}"));
    std::fs::write(&source, content).map_err(|e| format!("ocr failed: {e}"))?;
    let Some(ppm) = ppm else {
        return tesseract(&tess, &source, lang)
            .map(|t| (ws(&t), "tesseract"))
            .map_err(timed);
    };
    let prefix = tmp.path().join("page");
    let args: Vec<OsString> = [
        "-r".into(),
        "200".into(),
        "-png".into(),
        "-f".into(),
        "1".into(),
        "-l".into(),
        MAX_OCR_PAGES.to_string().into(),
        source.as_os_str().to_owned(),
        prefix.as_os_str().to_owned(),
    ]
    .into();
    match run(&ppm, &args, OCR_TIMEOUT) {
        Ok(d) if d.ok => {}
        Ok(d) => return Err(format!("pdftoppm failed: {}", clip(&d.stderr))),
        Err(RunError::Timeout) => return Err("ocr timed out".into()),
        Err(RunError::Io(e)) => return Err(format!("ocr failed: {e}")),
    }
    let mut pages: Vec<PathBuf> = std::fs::read_dir(tmp.path())
        .map_err(|e| format!("ocr failed: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            #[expect(
                clippy::case_sensitive_file_extension_comparisons,
                reason = "pdftoppm writes these names itself, in lower case"
            )]
            let png = name.ends_with(".png");
            name.starts_with("page") && png
        })
        .collect();
    pages.sort();
    if pages.is_empty() {
        return Err("pdftoppm produced no pages".into());
    }
    let mut texts = Vec::with_capacity(pages.len());
    for page in &pages {
        texts.push(tesseract(&tess, page, lang).map_err(timed)?);
    }
    Ok((ws(&texts.join("\n")), "pdftoppm+tesseract"))
}

/// OCR an image or PDF using tools found on `PATH`. Returns `Ok((text, method))` or `Err(reason)`;
/// the reason is e.g. `"tesseract not installed"`.
pub fn ocr(content: &[u8], kind: &str, lang: &str) -> Result<(String, &'static str), String> {
    ocr_with(content, kind, lang, &find_executable)
}
