//! File identification: magic bytes (via `infer` plus own table), OOXML members, extension.

use serde::Serialize;
use std::io::Cursor;

/// Result of [`sniff`]: a short `kind` name and its MIME type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Sniffed {
    /// pdf, png, jpeg, gif, tiff, bmp, webp, xlsx, docx, pptx, zip, ole, html, text or other.
    pub kind: &'static str,
    /// MIME type for `kind`.
    pub mime: &'static str,
}

/// Image kinds that OCR can read.
pub const IMAGE_KINDS: [&str; 6] = ["png", "jpeg", "gif", "tiff", "bmp", "webp"];

/// MIME type of a `kind` name (`application/octet-stream` for unknown names).
pub fn mime_of(kind: &str) -> &'static str {
    match kind {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "tiff" => "image/tiff",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "zip" => "application/zip",
        "ole" => "application/x-ole-storage",
        "html" => "text/html",
        "text" => "text/plain",
        _ => "application/octet-stream",
    }
}

fn result(kind: &'static str) -> Sniffed {
    Sniffed {
        kind,
        mime: mime_of(kind),
    }
}

fn ext_kind(ext: &str) -> Option<&'static str> {
    Some(match ext {
        ".pdf" => "pdf",
        ".png" => "png",
        ".jpg" | ".jpeg" => "jpeg",
        ".gif" => "gif",
        ".tif" | ".tiff" => "tiff",
        ".bmp" => "bmp",
        ".webp" => "webp",
        ".xlsx" => "xlsx",
        ".docx" => "docx",
        ".pptx" => "pptx",
        ".zip" => "zip",
        ".xls" | ".doc" | ".ppt" => "ole",
        ".htm" | ".html" => "html",
        ".txt" | ".csv" | ".xml" => "text",
        _ => return None,
    })
}

/// Lower-cased extension with the dot, as Python's `os.path.splitext` (leading dots of the
/// base name do not start an extension).
fn extension(file_name: &str) -> String {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or("");
    let trimmed = base.trim_start_matches('.');
    let lead = base.len() - trimmed.len();
    match trimmed.rfind('.') {
        Some(i) => base[lead + i..].to_lowercase(),
        None => String::new(),
    }
}

/// Classify a ZIP by member names: `Some("xlsx" | "docx" | "pptx" | "zip")`, `None` if unreadable.
pub(crate) fn zip_kind(content: &[u8]) -> Option<&'static str> {
    let archive = zip::ZipArchive::new(Cursor::new(content)).ok()?;
    let mut found = [false; 3];
    for name in archive.file_names().filter_map(Result::ok) {
        found[0] |= name.starts_with("xl/");
        found[1] |= name.starts_with("word/");
        found[2] |= name.starts_with("ppt/");
    }
    Some(if found[0] {
        "xlsx"
    } else if found[1] {
        "docx"
    } else if found[2] {
        "pptx"
    } else {
        "zip"
    })
}

fn infer_image(head: &[u8]) -> Option<&'static str> {
    let kind = infer::get(head)?;
    Some(match kind.mime_type() {
        "image/png" => "png",
        "image/jpeg" => "jpeg",
        "image/gif" => "gif",
        "image/tiff" => "tiff",
        "image/webp" => "webp",
        _ => return None,
    })
}

/// Identify a file: magic bytes first, then OOXML member names, then the extension.
pub fn sniff(content: &[u8], file_name: Option<&str>) -> Sniffed {
    let head = &content[..content.len().min(2048)];
    let ext = extension(file_name.unwrap_or(""));
    if memchr::memmem::find(&head[..head.len().min(1024)], b"%PDF-").is_some() {
        return result("pdf");
    }
    if let Some(kind) = infer_image(head) {
        return result(kind);
    }
    const MAGIC: [(&[u8], &str); 7] = [
        (b"\x89PNG\r\n\x1a\n", "png"),
        (b"\xff\xd8\xff", "jpeg"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"II*\x00", "tiff"),
        (b"MM\x00*", "tiff"),
        (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", "ole"),
    ];
    for (magic, kind) in MAGIC {
        if head.starts_with(magic) {
            return result(kind);
        }
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return result("webp");
    }
    if head.len() >= 14 && &head[..2] == b"BM" && head[6..10] == [0, 0, 0, 0] {
        return result("bmp");
    }
    if head.len() >= 4 && &head[..2] == b"PK" && (head[2..4] == [3, 4] || head[2..4] == [5, 6]) {
        let mut kind = zip_kind(content).unwrap_or("zip");
        if kind == "zip" {
            if let Some(by_ext @ ("xlsx" | "docx" | "pptx")) = ext_kind(&ext) {
                kind = by_ext;
            }
        }
        return result(kind);
    }
    let start = head
        .iter()
        .position(|b| !matches!(b, 0xef | 0xbb | 0xbf | b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(head.len());
    let lowered = head[start..].to_ascii_lowercase();
    if lowered.starts_with(b"<!doctype html")
        || lowered.starts_with(b"<html")
        || lowered.starts_with(b"<table")
        || memchr::memmem::find(&lowered[..lowered.len().min(1024)], b"<html").is_some()
    {
        return result("html");
    }
    let has_nul = memchr::memchr(0, head).is_some();
    if let Some(kind) = ext_kind(&ext) {
        if !(matches!(ext.as_str(), ".txt" | ".csv" | ".xml") && has_nul) {
            return result(kind);
        }
    }
    if !head.is_empty() && !has_nul {
        let controls = head
            .iter()
            .filter(|&&b| b < 32 && !matches!(b, 9 | 10 | 13))
            .count();
        if std::str::from_utf8(head).is_ok() || controls == 0 {
            return result("text");
        }
    }
    result("other")
}
