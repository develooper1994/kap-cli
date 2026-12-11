//! Download-only: save KAP files as they are, for people with their own parsers.
//! Nothing is parsed or written to the database.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde_json::{json, Value};

use kapetl_net::{api, KapClient};

use crate::output::Row;
use crate::pipeline::{attachment_path, COMPANY_ARCHIVE_PAUSE};

fn extension_for(content_type: &str) -> &'static str {
    match content_type {
        "application/pdf" => "pdf",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "text/html" => "html",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        _ => "bin",
    }
}

fn saved(kind: &str, what: String, path: &Path, bytes: u64) -> Row {
    json!({"kind": kind, "what": what, "path": path.display().to_string(), "bytes": bytes})
        .as_object()
        .cloned()
        .unwrap_or_default()
}

fn write_new(path: &Path, content: &[u8]) -> Result<u64> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)?;
    Ok(content.len() as u64)
}

/// The disclosure itself as KAP renders it to PDF (`BildirimPdf`).
pub fn disclosure_pdf(client: &KapClient, index: i64, dir: &Path) -> Result<Row> {
    let (content_type, content) = api::disclosure_pdf(client, index)?;
    if content_type == "text/html" || content_type == "application/json" {
        bail!("KAP returned {content_type} instead of a PDF for disclosure {index}.");
    }
    let path = dir.join(format!("{index}.{}", extension_for(&content_type)));
    let bytes = write_new(&path, &content)?;
    Ok(saved("pdf", index.to_string(), &path, bytes))
}

/// Every attachment of one disclosure, into `<dir>/<index>/`. Existing files are kept.
pub fn disclosure_attachments(client: &KapClient, index: i64, dir: &Path) -> Result<Vec<Row>> {
    let detail = api::disclosure_detail(client, index)?;
    let mut out = Vec::new();
    for item in detail["attachments"].as_array().into_iter().flatten() {
        let Some(obj_id) = item["objId"].as_str() else {
            continue;
        };
        let path = attachment_path(dir, index, obj_id, item["fileName"].as_str());
        let bytes = if path.exists() {
            std::fs::metadata(&path)?.len()
        } else {
            std::fs::create_dir_all(path.parent().unwrap())?;
            api::attachment_to_file(client, obj_id, &path)?.1
        };
        out.push(saved(
            "attachment",
            format!("{index} {}", item["fileName"].as_str().unwrap_or(obj_id)),
            &path,
            bytes,
        ));
    }
    if out.is_empty() {
        out.push(json!({"kind": "attachment", "what": index.to_string(), "path": Value::Null, "bytes": 0})
            .as_object().cloned().unwrap_or_default());
    }
    Ok(out)
}

/// One company's statement ZIP for one period (XLS files as KAP serves them).
pub fn company_statements(
    client: &KapClient,
    member_oid: &str,
    label: &str,
    year: i64,
    period: i64,
    dir: &Path,
) -> Result<Row> {
    client.pause(COMPANY_ARCHIVE_PAUSE);
    std::fs::create_dir_all(dir)?;
    let safe: String = label
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path: PathBuf = dir.join(format!("{safe}_{year}_{period}.zip"));
    let (y, p) = crate::pipeline::kap_period(year, period)?;
    let bytes = api::financial_report_archive(client, member_oid, y, p, &path)?;
    Ok(saved(
        "statements",
        format!("{label} {year}/{period}"),
        &path,
        bytes,
    ))
}

/// All companies' statements for one period (tens of MB).
pub fn market_statements(client: &KapClient, year: i64, period: i64, dir: &Path) -> Result<Row> {
    let (y, p) = crate::pipeline::kap_period(year, period)?;
    if !api::financial_period_exists(client, y, p)? {
        bail!("KAP has no market archive for {year}/{period}.");
    }
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("kap_statements_{year}_{period}.zip"));
    let bytes = api::financial_period_archive(client, y, p, &path)?;
    Ok(saved("market", format!("{year}/{period}"), &path, bytes))
}
