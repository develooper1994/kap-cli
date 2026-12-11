//! A small read-only JSON HTTP API over the offline database, so code (an AI's code-act
//! sandbox, a notebook, another program) can query it without the CLI.
//!
//! It listens on 127.0.0.1 by default and only reads. `/latest` asks KAP live and is on only
//! when the server was started with `--live`.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Response, Server};

use kapetl_net::KapClient;
use kapetl_store::Store;

use crate::pipeline::today;
use crate::read;

pub const ENDPOINTS: [(&str, &str); 12] = [
    (
        "/v1/capabilities",
        "versioned, machine-readable capability discovery",
    ),
    ("/status", "what is loaded"),
    ("/sources", "where each table's data comes from"),
    ("/find?q=türk hava&limit=20", "resolve names to codes"),
    ("/company?name=aselsan", "one company's summary"),
    (
        "/financials?name=ASELS&year=2025&period=yıllık&table=bilanço,gelir&all_rows=0",
        "statement lines",
    ),
    (
        "/news?name=ASELS&days=7&class=özel durum&limit=50",
        "loaded disclosures",
    ),
    (
        "/calendar?name=ASELS&days=30",
        "expected filings and corporate actions",
    ),
    (
        "/search?q=temettü&limit=20",
        "full-text search in loaded disclosure text",
    ),
    ("/sql?q=SELECT ...", "read-only SQL; rows as JSON"),
    (
        "/latest?limit=50",
        "newest disclosures live from KAP (server started with --live)",
    ),
    ("/", "this list"),
];

fn query_map(url: &str) -> (String, HashMap<String, String>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let params = form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    (path.trim_end_matches('/').to_string(), params)
}

fn num(params: &HashMap<String, String>, key: &str, default: i64) -> i64 {
    params
        .get(key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// `limit` parameter; a missing, negative or malformed value gives the default.
fn limit(params: &HashMap<String, String>, default: usize) -> usize {
    params
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn route(
    store: &Store,
    db: &Path,
    client: Option<&KapClient>,
    path: &str,
    p: &HashMap<String, String>,
) -> Result<Value, (u16, String)> {
    let need = |key: &str| {
        p.get(key)
            .filter(|v| !v.trim().is_empty())
            .map(String::as_str)
            .ok_or_else(|| (400, format!("missing parameter '{key}'")))
    };
    let opt = |key: &str| {
        p.get(key)
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
    };
    let fail = |e: anyhow::Error| (422, format!("{e:#}"));
    match path {
        "" => Ok(json!(ENDPOINTS
            .iter()
            .map(|(e, d)| json!({"endpoint": e, "about": d}))
            .collect::<Vec<_>>())),
        // Advertise only implemented v1 operations, not legacy reads or planned routes.
        "/v1/capabilities" => Ok(crate::CAPABILITIES.to_json()),
        "/status" => read::status(store, db).map_err(fail),
        "/sources" => read::sources(store).map(|r| json!(r)).map_err(fail),
        "/find" => read::find(store, need("q")?, limit(p, 20))
            .map(|r| json!(r))
            .map_err(fail),
        "/company" => read::company_summary(store, need("name")?)
            .map(Value::Object)
            .map_err(fail),
        "/financials" => read::financials(
            store,
            need("name")?,
            opt("year"),
            opt("period"),
            opt("table").unwrap_or("bilanço,gelir"),
            matches!(opt("all_rows"), Some("1" | "true" | "yes")),
        )
        .map(|(heading, rows)| json!({"statement": heading, "rows": rows}))
        .map_err(fail),
        "/news" => read::news(
            store,
            opt("name"),
            num(p, "days", 7),
            opt("class"),
            num(p, "limit", 50),
            today(),
        )
        .map(|r| json!(r))
        .map_err(fail),
        "/calendar" => read::calendar(store, opt("name"), num(p, "days", 30), today())
            .map(|r| json!(r))
            .map_err(fail),
        "/search" => read::search(store, need("q")?, num(p, "limit", 20))
            .map(|r| json!(r))
            .map_err(fail),
        "/sql" => read::sql_readonly(db, need("q")?)
            .map(|r| json!(r))
            .map_err(fail),
        "/latest" => match client {
            Some(c) => read::latest_live(c, None, limit(p, 50))
                .map(|r| json!(r))
                .map_err(fail),
            None => Err((
                403,
                "live requests are off; start the server with --live".into(),
            )),
        },
        _ => Err((404, format!("unknown endpoint {path}; GET / lists them"))),
    }
}

/// Serve until the process is stopped. Requests are answered one at a time (SQLite reads are
/// fast; the store connection is not shared across threads).
pub fn serve(
    store: &Store,
    db: &Path,
    address: &str,
    client: Option<&KapClient>,
    log: bool,
) -> Result<()> {
    let server =
        Server::http(address).map_err(|e| anyhow::anyhow!("cannot listen on {address}: {e}"))?;
    eprintln!(
        "kapetl API on http://{address}/ (read-only{}); Ctrl+C stops it",
        if client.is_some() {
            ", /latest live"
        } else {
            ""
        }
    );
    let json_type = Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap();
    for request in server.incoming_requests() {
        let (path, params) = query_map(request.url());
        let (status, body) = if *request.method() != Method::Get {
            (405, json!({"error": "only GET"}))
        } else {
            match route(store, db, client, &path, &params) {
                Ok(v) => (200, v),
                Err((code, message)) => (code, json!({"error": message})),
            }
        };
        if log {
            eprintln!("{} {} {}", status, request.method(), request.url());
        }
        let response = Response::from_data(serde_json::to_vec(&body)?)
            .with_status_code(status)
            .with_header(json_type.clone());
        let _ = request.respond(response);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_v1_contract_without_using_upstream() {
        let store = Store::open_in_memory().unwrap();
        let db = Path::new("unused.sqlite");
        let params = HashMap::new();
        let client = KapClient::builder()
            .transport(std::sync::Arc::new(kapetl_net::mock::MockTransport::new()))
            .retries(0)
            .build();
        let expected = json!({
            "product": "kap",
            "api_version": "v1",
            "read_source": "local",
            "datasets": [],
            "operations": ["getCapabilities"],
        });
        for transport in [None, Some(&client)] {
            assert_eq!(
                route(&store, db, transport, "/v1/capabilities", &params).unwrap(),
                expected
            );
        }
        assert_eq!(client.requests(), 0);
    }

    #[test]
    fn routes_on_an_empty_database() {
        let store = Store::open_in_memory().unwrap();
        let db = Path::new("missing.sqlite");
        let none = HashMap::new();
        assert!(
            route(&store, db, None, "", &none)
                .unwrap()
                .as_array()
                .unwrap()
                .len()
                > 5
        );
        assert!(
            route(&store, db, None, "/sources", &none)
                .unwrap()
                .as_array()
                .unwrap()
                .len()
                > 5
        );
        assert_eq!(route(&store, db, None, "/find", &none).unwrap_err().0, 400);
        assert_eq!(
            route(&store, db, None, "/latest", &none).unwrap_err().0,
            403
        );
        assert_eq!(route(&store, db, None, "/nope", &none).unwrap_err().0, 404);
        let (path, params) = query_map("/news/?name=T%C3%BCrk+Hava&days=3");
        assert_eq!(path, "/news");
        assert_eq!(params["name"], "Türk Hava");
    }
}
