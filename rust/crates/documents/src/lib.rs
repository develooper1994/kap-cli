//! Deterministic, pre-AI handling of KAP attachments.
//!
//! Identify a file ([`sniff`]), extract text when that is possible without a model, say when
//! OCR is needed, classify well-known report types and pull a few fields from them
//! ([`analyse`]). Port of `kapetl/documents.py`.
//!
//! Nothing here panics or returns an error on bad input: problems are reported in
//! [`Analysis::errors`]. All functions are thread-safe and may be called from rayon workers.
//!
//! PDF text uses `lopdf` first (proper font encodings), then a tolerant built-in scan of the
//! content streams. Decompression is capped (20 MiB per stream, 200 MiB per file); when a cap
//! is hit `lopdf` (which has no cap) is not used.
//!
//! Part of [kapetl](https://github.com/develooper1994/kap-cli). Its Rust API serves the `kapetl`
//! command and Python package and may change in any release; the stable interfaces are the
//! command line, the database schema and the Python API (README, "Kararlılık").

mod classify;
mod extract;
mod ocr;
mod office;
mod pdf;
mod sniff;
mod text;

pub use classify::{classify_report, ReportType, REPORT_TYPES};
pub use extract::{
    extract_assembly, extract_audit, extract_dividend, extract_portfolio, extractor_for, iso_date,
    Extracted, Extractor,
};
pub use ocr::{find_executable, ocr, ocr_with, MAX_OCR_PAGES, OCR_TIMEOUT};
pub use pdf::{pdf_info, pdf_text, PdfInfo, MAX_STREAM, MAX_TOTAL};
pub use sniff::{mime_of, sniff, Sniffed, IMAGE_KINDS};
pub use text::{fold, tr_number};

use serde::Serialize;
use serde_json::{Map, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

/// Less text than this per page suggests OCR is needed.
pub const MIN_CHARS_PER_PAGE: usize = 80;

/// Text, method, notes and PDF facts from one extraction attempt.
type Extraction = (String, &'static str, Vec<String>, Option<(PdfInfo, bool)>);

/// Result of [`analyse`]; serialises to the same keys as the Python dict.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Analysis {
    /// File kind, see [`sniff`].
    pub kind: String,
    /// MIME type for `kind`.
    pub mime: String,
    /// Page count (PDF only).
    pub pages: Option<u64>,
    /// A text layer (or any extracted text) exists.
    pub has_text: bool,
    /// PDF with images and no text layer.
    pub scanned: bool,
    /// The content is probably an image and needs OCR to be read.
    pub needs_ocr: bool,
    /// Extracted text, cut to `max_chars` characters.
    pub text: String,
    /// `lopdf`, `stdlib`, `xlsx`, `xls`, `docx`, `pptx`, `html`, `text`, an OCR method or `none`.
    pub text_method: String,
    /// A [`REPORT_TYPES`] key or `other`.
    pub report_type: String,
    /// Extracted fields (an empty object when none).
    pub fields: Value,
    /// `high`, `medium` or `low`.
    pub confidence: String,
    /// Non-fatal problems.
    pub errors: Vec<String>,
}

/// Identify, extract text, classify and extract fields. Never panics.
///
/// `use_ocr` runs `tesseract`/`pdftoppm` (when on `PATH`) for image-only content;
/// `max_chars` caps the returned text length in characters.
pub fn analyse(
    content: &[u8],
    file_name: Option<&str>,
    title: Option<&str>,
    subject: Option<&str>,
    use_ocr: bool,
    max_chars: usize,
) -> Analysis {
    analyse_with(
        content,
        file_name,
        title,
        subject,
        use_ocr,
        max_chars,
        &find_executable,
    )
}

/// [`analyse`] with an explicit executable finder (used to test OCR availability handling).
pub fn analyse_with(
    content: &[u8],
    file_name: Option<&str>,
    title: Option<&str>,
    subject: Option<&str>,
    use_ocr: bool,
    max_chars: usize,
    finder: &dyn Fn(&str) -> Option<PathBuf>,
) -> Analysis {
    let kind_info = sniff(content, file_name);
    let kind = kind_info.kind;
    let mut result = Analysis {
        kind: kind.to_string(),
        mime: kind_info.mime.to_string(),
        pages: None,
        has_text: false,
        scanned: false,
        needs_ocr: false,
        text: String::new(),
        text_method: "none".into(),
        report_type: "other".into(),
        fields: Value::Object(Map::new()),
        confidence: "low".into(),
        errors: Vec::new(),
    };
    let mut text = String::new();
    let mut method: &str = "none";

    let extraction = catch_unwind(AssertUnwindSafe(|| -> Result<Extraction, String> {
        let mut notes = Vec::new();
        let mut pdf_facts = None;
        let (t, m) = match kind {
            "pdf" => {
                let (info, scan_text, truncated) = pdf::info_and_text(content);
                if info.encrypted {
                    notes.push("pdf is encrypted; text may be unreadable".to_string());
                }
                let (t, m) = pdf::finish_text(content, scan_text, truncated, true);
                pdf_facts = Some((info, false));
                (t, m)
            }
            "xlsx" => (office::xlsx_text(content)?, "xlsx"),
            "docx" => (office::ooxml_text(content, "word/")?, "docx"),
            "pptx" => (office::ooxml_text(content, "ppt/slides/")?, "pptx"),
            "html" => (office::html_text(content), "html"),
            "text" => (office::plain_text(content), "text"),
            "ole" => match office::xls_text(content) {
                Ok(t) if !t.is_empty() => (t, "xls"),
                _ => {
                    notes.push("old Office binary format: no text extraction".to_string());
                    (String::new(), "none")
                }
            },
            "zip" => {
                notes.push("zip archive: extract members and analyse them separately".to_string());
                (String::new(), "none")
            }
            _ => (String::new(), "none"),
        };
        Ok((t, m, notes, pdf_facts))
    }));

    match extraction {
        Ok(Ok((t, m, notes, pdf_facts))) => {
            text = t;
            method = m;
            result.errors.extend(notes);
            if let Some((info, _)) = pdf_facts {
                result.pages = Some(info.pages);
                result.scanned = info.scanned;
                result.has_text = info.has_text;
                // Very little text for the page count: scanned pages or fonts without a usable
                // encoding; OCR is the way to read it.
                let sparse = info.images > 0
                    && text.trim().chars().count()
                        < MIN_CHARS_PER_PAGE.saturating_mul(
                            usize::try_from(info.pages.max(1)).unwrap_or(usize::MAX),
                        );
                result.needs_ocr = (text.is_empty()
                    && (info.scanned || info.images > 0 || !info.has_text))
                    || (!text.is_empty() && sparse);
                if !text.is_empty() && sparse {
                    result.errors.push(
                        "little text next to page images; the content is probably an image (OCR needed)".into(),
                    );
                }
            }
        }
        Ok(Err(error)) => result
            .errors
            .push(format!("text extraction failed: {error}")),
        Err(_) => result
            .errors
            .push("text extraction failed: internal error".into()),
    }
    if IMAGE_KINDS.contains(&kind) {
        result.needs_ocr = true;
    }

    if result.needs_ocr && use_ocr {
        match ocr_with(content, kind, "tur", finder) {
            Err(reason) => result.errors.push(reason),
            Ok((ocr_text, ocr_method)) => {
                if !ocr_text.is_empty() {
                    text = ocr_text;
                    method = ocr_method;
                    result.needs_ocr = false;
                }
            }
        }
    }
    result.has_text = result.has_text || !text.is_empty();
    result.text_method = if text.is_empty() {
        "none".into()
    } else {
        method.into()
    };
    let report_type = classify_report(title, subject, file_name);
    result.report_type = report_type.into();
    if !text.is_empty() {
        if let Some(extractor) = extractor_for(report_type) {
            match catch_unwind(AssertUnwindSafe(|| extractor(&text))) {
                Ok(found) => {
                    result.fields = found.fields;
                    result.confidence = found.confidence.into();
                }
                Err(_) => result
                    .errors
                    .push("field extraction failed: internal error".into()),
            }
        }
    }
    result.text = text::take_chars(&text, max_chars).to_string();
    result
}

#[cfg(test)]
mod tests;
