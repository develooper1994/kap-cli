//! The JSON output of the read commands is part of the public interface (README, "Kararlılık"):
//! `--format json|jsonl|csv` of `company`, `financials`, `news`, `calendar`, `find`, `search`,
//! `status` and `sources`, the `serve` endpoints that return the same data, and the Python
//! `Database` methods built on the same functions. This test records the field names and value
//! types (not the values) for a small offline database and fails when they change. Adding a
//! field is fine (MINOR); renaming or removing one breaks scripts (MAJOR). Note it in
//! CHANGELOG.md and refresh with `UPDATE_SNAPSHOTS=1 cargo test -p kapetl --test output_surface`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use kapetl::pipeline::Pipeline;
use kapetl::read;
use kapetl_store::Store;
use serde_json::{json, Value};

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Field paths and the value types seen at each, arrays merged into `[]`.
fn shape(
    v: &Value,
    path: &str,
    out: &mut BTreeMap<String, std::collections::BTreeSet<&'static str>>,
) {
    out.entry(path.to_string()).or_default().insert(kind(v));
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                shape(child, &format!("{path}.{k}"), out);
            }
        }
        Value::Array(items) => {
            for item in items {
                shape(item, &format!("{path}[]"), out);
            }
        }
        _ => {}
    }
}

fn describe(name: &str, v: &Value, text: &mut String) {
    let mut map = BTreeMap::new();
    shape(v, "", &mut map);
    text.push_str(&format!("{name}\n"));
    for (path, kinds) in map {
        let kinds: Vec<&str> = kinds.into_iter().collect();
        text.push_str(&format!(
            "  {} {}\n",
            if path.is_empty() { "." } else { &path },
            kinds.join("|")
        ));
    }
}

fn fixture(dir: &Path) -> Store {
    let store = Store::open(dir.join("kap.sqlite")).unwrap();
    store
        .upsert_companies(
            &[json!({"mkkMemberOid": "m1", "kapMemberOid": "k1", "stockCode": "ASELS",
                "kapMemberTitle": "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş.", "payIslemDurumu": "1"})],
            "IGS",
            "A",
        )
        .unwrap();
    // one statement from the market archive fixture
    let zip_path = dir.join("market.zip");
    {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/data");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file(
            "ASELS_1500_2025_4.xls",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&std::fs::read(data.join("asels.xls")).unwrap())
            .unwrap();
        zip.finish().unwrap();
    }
    Pipeline::new(&store, None, Box::new(|_| {}))
        .load_archive_file(&zip_path, false)
        .unwrap();
    store.link_statements().unwrap();
    let disclosure = json!({"disclosureBasic": {"disclosureIndex": 1500, "publishDate": "04.12.2026 10:00:00",
        "title": "Kâr Payı Dağıtımı", "summary": "Temettü", "disclosureClass": "ODA",
        "mkkMemberOid": "m1", "stockCode": "ASELS", "companyName": "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş."}});
    store
        .store_detail(&json!({"disclosure": disclosure, "disclosureBody": ["<p>Nakit temettü ödemesi yapılacaktır.</p>"]}))
        .unwrap();
    store
        .upsert_expected(
            &[json!({"kapTitle": "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş.", "stockCode": "ASELS",
                "subject": "Finansal Rapor", "ruleTypeTerm": "Yıllık", "year": 2026,
                "startDate": "2026-12-01", "endDate": "2026-12-31", "ruleOid": "r1"})],
            "company",
        )
        .unwrap();
    store
        .upsert_ca(&[json!({"date": "2026/12/10",
            "dividendPayment": {"companies": ["ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş."], "disclosureIndex": [1500], "count": 1}})])
        .unwrap();
    store
}

#[test]
fn read_output_matches_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let store = fixture(dir.path());
    let today = jiff::civil::date(2026, 12, 6);
    let db = dir.path().join("kap.sqlite");
    let mut text = String::new();
    let mut add = |name: &str, v: Value| {
        let empty = match &v {
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => false,
        };
        assert!(
            !empty,
            "{name} returned nothing; the fixture no longer covers it"
        );
        describe(name, &v, &mut text);
    };
    add(
        "company",
        Value::Object(read::company_summary(&store, "aselsan").unwrap()),
    );
    let (heading, rows) =
        read::financials(&store, "aselsan", None, None, "bilanço,gelir", false).unwrap();
    add("financials", json!({"statement": heading, "rows": rows}));
    add(
        "news",
        json!(read::news(&store, Some("aselsan"), 7, None, 50, today).unwrap()),
    );
    add(
        "calendar",
        json!(read::calendar(&store, None, 30, today).unwrap()),
    );
    add("find", json!(read::find(&store, "aselsan", 20).unwrap()));
    if store.has_fts {
        add(
            "search",
            json!(read::search(&store, "temettü", 20).unwrap()),
        );
    }
    add("status", read::status(&store, &db).unwrap());
    add("sources", json!(read::sources(&store).unwrap()));
    // serve: endpoint paths and parameter names (responses are the shapes above;
    // /financials wraps them as {"statement", "rows"})
    text.push_str("serve\n");
    for (endpoint, _) in kapetl::serve::ENDPOINTS {
        let (path, query) = endpoint.split_once('?').unwrap_or((endpoint, ""));
        let params: Vec<&str> = query
            .split('&')
            .filter(|kv| !kv.is_empty())
            .map(|kv| kv.split('=').next().unwrap())
            .collect();
        text.push_str(&format!("  {path} {}\n", params.join(",")).trim_end());
        text.push('\n');
    }

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/output.txt");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        text == expected,
        "the JSON output of a read command changed. If this is intended, note it in CHANGELOG.md \
         (renaming or removing a field is a breaking change) and run \
         UPDATE_SNAPSHOTS=1 cargo test -p kapetl --test output_surface\n--- actual ---\n{text}"
    );
}
