//! Parity with the Python reference (expected files produced by `kapetl.parse`) plus the
//! intent of `ParseTests`, `ArchiveAndXlsxTests` and `SectorTreeTests` from `test_kapetl.py`.

use kapetl_parse::*;
use serde_json::{json, Value};
use std::io::{Cursor, Write};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/").to_string() + name)
        .unwrap()
}

fn expected(name: &str) -> Value {
    serde_json::from_slice(&data(name)).unwrap()
}

fn assert_same(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => {
            assert_eq!(
                a.keys().collect::<std::collections::BTreeSet<_>>(),
                e.keys().collect::<std::collections::BTreeSet<_>>(),
                "keys at {path}"
            );
            for (k, v) in e {
                assert_same(&a[k], v, &format!("{path}.{k}"));
            }
        }
        (Value::Array(a), Value::Array(e)) => {
            assert_eq!(a.len(), e.len(), "length at {path}");
            for (i, (x, y)) in a.iter().zip(e).enumerate() {
                assert_same(x, y, &format!("{path}[{i}]"));
            }
        }
        (Value::Number(a), Value::Number(e)) => {
            assert_eq!(a.as_f64(), e.as_f64(), "number at {path}");
        }
        _ => assert_eq!(actual, expected, "at {path}"),
    }
}

#[test]
fn statement_parity() {
    for name in ["asels", "ulufa"] {
        let parsed = parse_statement(&data(&format!("{name}.xls")));
        assert!(!parsed.rows.is_empty());
        let actual = serde_json::to_value(&parsed).unwrap();
        assert_same(&actual, &expected(&format!("{name}.expected.json")), name);
    }
}

#[test]
fn group_list_parity() {
    let members = parse_group_list(&data("sectors.xlsx")).unwrap();
    assert!(!members.is_empty());
    let actual: Value = members
        .iter()
        .map(|(g, p, c, t)| json!([g, p, c, t]))
        .collect();
    assert_same(&actual, &expected("sectors.expected.json"), "sectors");
}

#[test]
fn sector_tree_parity() {
    let text = String::from_utf8(data("sector_page.html")).unwrap();
    let pairs = parse_sector_tree(&text);
    assert!(!pairs.is_empty());
    let actual: Value = pairs.iter().map(|(m, s)| json!([m, s])).collect();
    assert_same(&actual, &expected("sector_tree.expected.json"), "tree");
}

// --- unit cases from test_kapetl.py -------------------------------------------------------

const ROLE: &str = "finance_role_210015";

fn label_row(
    order: u32,
    label: &str,
    cells: &[(u32, &str, &str)],
    footnote: Option<&str>,
    abs: bool,
) -> String {
    let note = footnote
        .map(|f| format!("<td class=\"taxonomy-footnote-cell\"><div><div class=\"taxonomy-footnote-value\">{f}</div></div></td>"))
        .unwrap_or_default();
    let mut values = String::new();
    for (key, title, text) in cells {
        let attr = if title.is_empty() {
            String::new()
        } else {
            format!(" title=\"{title}\"")
        };
        values += &format!("<td class=\"taxonomy-context-value col-order-class-{key}\"><div><div class=\"gwt-Label\"{attr}>{text}</div></div></td>");
    }
    format!("<tr class=\"{ROLE}-row-{order}{}\"><td class=\"taxonomy-field-title\"><table class=\"taxonomy-title-panel verboseLabel\"><tbody><tr><td><div class=\"gwt-Label\">{label}</div></td><td></td></tr></tbody></table></td>{note}{values}</tr>",
        if abs { " abstract-row" } else { "" })
}

fn header_cell(text: &str, span: u32) -> String {
    format!("<td colspan=\"{span}\" class=\"context-header taxonomy-dimensional-header-cell\"><div><div>{text}</div></div></td>")
}

fn statement(header_rows: &[String], data_rows: &[String]) -> String {
    format!("<html><body><h1>ABC A.Ş.</h1><h1>Finansal Rapor</h1><div>Gönderim Tarihi:22.04.2026 18:23:26</div><div>Bildirim Tipi:FR</div><div>Yıl:2026</div><div>Periyot:1</div><table class=\"financial-header-table\"><tbody><tr><td class=\"financial-header-title\">Sunum Para Birimi</td><td>1.000 TL</td></tr><tr><td class=\"financial-header-title\">Finansal Tablo Niteliği</td><td>Konsolide</td></tr></tbody></table><table class=\"financial-table tbl_{ROLE}\"><tbody>{}{}</tbody></table></body></html>",
        header_rows.concat(), data_rows.concat())
}

fn single() -> String {
    statement(
        &[format!(
            "<tr><td colspan=\"3\"></td>{}{}</tr>",
            header_cell("Cari Dönem<br>31.03.2026", 1),
            header_cell("Önceki Dönem<br>31.12.2025", 1)
        )],
        &[
            label_row(3, "VARLIKLAR", &[], None, true),
            label_row(
                4,
                "Nakit ve Nakit Benzerleri",
                &[(4, "29086476", "29.086.476"), (5, "(1.234)", "(1.234)")],
                Some("5"),
                false,
            ),
        ],
    )
}

fn two_level() -> String {
    let three = ["TP", "YP", "Toplam", "TP", "YP", "Toplam"];
    statement(
        &[
            format!(
                "<tr><td colspan=\"3\"></td>{}{}</tr>",
                header_cell("Cari Dönem<br>31.03.2026", 3),
                header_cell("Önceki Dönem<br>31.12.2025", 3)
            ),
            format!(
                "<tr><td colspan=\"3\"></td>{}</tr>",
                three.iter().map(|h| header_cell(h, 1)).collect::<String>()
            ),
        ],
        &[label_row(
            4,
            "Nakit",
            &[
                (4, "10598", "10.598"),
                (5, "", ""),
                (6, "10598", "10.598"),
                (7, "10693", "10.693"),
                (8, "", ""),
                (9, "10693", "10.693"),
            ],
            None,
            false,
        )],
    )
}

#[test]
fn statement_kinds() {
    for (role, kind) in [
        (Some("finance_role_210015"), "balance_sheet"),
        (Some("finance_role_210500"), "off_balance_sheet"),
        (Some("finance_role_420000"), "comprehensive_income"),
        (Some("finance_role_310000"), "income_statement"),
        (Some("finance_role_510000"), "cash_flow"),
        (Some("finance_role_610000"), "equity_changes"),
        (Some("finance_role_990000"), "other"),
        (None, "other"),
    ] {
        assert_eq!(statement_kind(role), kind, "{role:?}");
    }
}

#[test]
fn single_level_statement() {
    let parsed = parse_statement(single().as_bytes());
    let meta = &parsed.meta;
    assert_eq!(meta.currency.as_deref(), Some("TL"));
    assert_eq!(meta.scale, Some(1000));
    assert_eq!(meta.consolidation.as_deref(), Some("Konsolide"));
    assert_eq!((meta.year, meta.period), (Some(2026), Some(1)));
    assert_eq!(meta.publish_time.as_deref(), Some("2026-04-22 18:23:26"));
    assert_eq!(meta.company_title.as_deref(), Some("ABC A.Ş."));
    assert_eq!(meta.disclosure_type.as_deref(), Some("FR"));
    assert_eq!(parsed.rows.len(), 2);
    let (abstract_row, row) = (&parsed.rows[0], &parsed.rows[1]);
    assert!(abstract_row.is_abstract);
    assert_eq!(row.kind, "balance_sheet");
    assert_eq!(row.label, "Nakit ve Nakit Benzerleri");
    assert_eq!(row.footnote.as_deref(), Some("5"));
    let labels: Vec<_> = row
        .values
        .iter()
        .map(|v| v.column_label.clone().unwrap())
        .collect();
    assert_eq!(labels, ["Cari Dönem 31.03.2026", "Önceki Dönem 31.12.2025"]);
    let numbers: Vec<_> = row.values.iter().map(|v| v.value).collect();
    assert_eq!(numbers, [Some(29086476.0), Some(-1234.0)]);
}

#[test]
fn two_level_statement() {
    let parsed = parse_statement(two_level().as_bytes());
    let row = &parsed.rows[0];
    let labels: Vec<_> = row
        .values
        .iter()
        .map(|v| v.column_label.clone().unwrap())
        .collect();
    let mut want = Vec::new();
    for p in ["Cari Dönem 31.03.2026", "Önceki Dönem 31.12.2025"] {
        for s in ["TP", "YP", "Toplam"] {
            want.push(format!("{p} / {s}"));
        }
    }
    assert_eq!(labels, want);
    let numbers: Vec<_> = row.values.iter().map(|v| v.value).collect();
    assert_eq!(
        numbers,
        [
            Some(10598.0),
            None,
            Some(10598.0),
            Some(10693.0),
            None,
            Some(10693.0)
        ]
    );
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn replace_all(hay: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < hay.len() {
        if hay[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

fn xlsx(rows: &[&[&str]]) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut cells = String::new();
    for (r, row) in rows.iter().enumerate() {
        let mut parts = String::new();
        for (c, text) in row.iter().enumerate() {
            strings.push(*text);
            parts += &format!(
                "<c r=\"{}{}\" t=\"s\"><v>{}</v></c>",
                (b'A' + u8::try_from(c).unwrap()) as char,
                r + 1,
                strings.len() - 1
            );
        }
        cells += &format!("<row r=\"{}\">{parts}</row>", r + 1);
    }
    let ns = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
    let shared = format!(
        "<sst {ns}>{}</sst>",
        strings
            .iter()
            .map(|s| format!("<si><t>{s}</t></si>"))
            .collect::<String>()
    );
    let sheet = format!("<worksheet {ns}><sheetData>{cells}</sheetData></worksheet>");
    make_zip(&[
        ("xl/sharedStrings.xml", shared.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

#[test]
fn archive_utf8_names_without_flag() {
    let raw = make_zip(&[
        ("Dxxnem4Ekler/x.pdf", b"%PDF"),
        ("ABC_123_2025_4.xls", b"<html/>"),
    ]);
    let raw = replace_all(&raw, b"Dxxnem", "Dönem".as_bytes());
    assert_eq!(
        zip_name("Dönem4Ekler/x.pdf".as_bytes()),
        "Dönem4Ekler/x.pdf"
    );
    assert_eq!(zip_name(&[b'a', 0x94]), "aö"); // cp437 fallback
    assert_eq!(zip_name(&[0x80, 0x7f]), "Ç\u{7f}"); // both sides of the ASCII boundary
    let entries = iter_statement_archive(Cursor::new(raw.clone())).unwrap();
    assert_eq!(
        entries,
        vec![("ABC".to_string(), 123, 2025, 4, b"<html/>".to_vec())]
    );
    let archive = StatementArchive::from_bytes(raw).unwrap();
    assert_eq!(archive.members().len(), 1);
    assert_eq!(archive.read(&archive.members()[0]).unwrap(), b"<html/>");
}

#[test]
fn archive_from_file_parses_members() {
    let xls = data("asels.xls");
    let raw = make_zip(&[("readme.txt", b"x"), ("ASELS_7_2025_4.xls", &xls)]);
    let dir = std::env::temp_dir().join(format!("kapetl-archive-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("market.zip");
    std::fs::write(&path, &raw).unwrap();

    let entries = read_statement_archive(&path).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "ASELS");
    assert_eq!(entries[0].4, xls);

    let archive = StatementArchive::open(&path).unwrap();
    let parsed = archive.parse(&archive.members()[0]).unwrap();
    assert_eq!(parsed, parse_statement(&xls));
    assert!(!parsed.rows.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn item_export() {
    let header = [
        "Şirket",
        "Bildirim ID",
        "Gönderim",
        "Yıl",
        "Dönem",
        "Nitelik",
        "Para",
        "Düzen",
        "Toplam Varlıklar",
        "Net Kâr",
    ];
    let row = [
        "ABC A.Ş.",
        "123",
        "04.12.2026 23:27:01",
        "2025",
        "4",
        "Konsolide",
        "1.000 TL",
        "Cari",
        "1.234",
        "(5,5)",
    ];
    let book = xlsx(&[&["Rapor"], &["Başlık"], &header, &row, &["", ""]]);
    let labels = [(
        "Toplam Varlıklar".to_string(),
        "ifrs-full_Assets".to_string(),
    )]
    .into();
    let records = parse_item_export(&book, Some(&labels)).unwrap();
    assert_eq!(records.len(), 2);
    let first = &records[0];
    assert_eq!(
        (first.disclosure_index, first.year, first.period),
        (123, 2025, 4)
    );
    assert_eq!(
        (first.currency.as_deref(), first.scale),
        (Some("TL"), Some(1000))
    );
    assert_eq!(first.publish_time.as_deref(), Some("2026-12-04 23:27:01"));
    assert_eq!(
        (first.item_id.as_deref(), first.value),
        (Some("ifrs-full_Assets"), Some(1234.0))
    );
    assert_eq!(
        (records[1].item_id.as_deref(), records[1].value),
        (None, Some(-5.5))
    );
    assert!(parse_item_export(&xlsx(&[&["a", "b", "c"]]), None)
        .unwrap()
        .is_empty());
}

#[test]
fn group_list_blocks() {
    let book = xlsx(&[
        &["Endeksler Listesi"],
        &["BIST 30"],
        &["Sıra", "Kod", "Şirket Unvanı"],
        &["1", "ABC", "ABC A.Ş."],
        &["2", "DEF", "DEF A.Ş."],
        &["BIST BOŞ"],
        &["Sıra", "Kod", "Şirket Unvanı"],
        &["Kayıt Bulunamadı"],
    ]);
    let members = parse_group_list(&book).unwrap();
    assert_eq!(
        members,
        vec![
            (
                "BIST 30".to_string(),
                Some(1),
                "ABC".to_string(),
                "ABC A.Ş.".to_string()
            ),
            (
                "BIST 30".to_string(),
                Some(2),
                "DEF".to_string(),
                "DEF A.Ş.".to_string()
            ),
        ]
    );
}

#[test]
fn xlsx_with_doctype_is_rejected() {
    let evil = make_zip(&[
        (
            "xl/sharedStrings.xml",
            b"<!DOCTYPE x [<!ENTITY a \"b\">]><sst/>",
        ),
        ("xl/worksheets/sheet1.xml", b"<worksheet/>"),
    ]);
    assert!(matches!(read_xlsx_rows(&evil), Err(ParseError::Dtd)));
    let evil_sheet = make_zip(&[("xl/worksheets/sheet1.xml", b"<!doctype x><worksheet/>")]);
    assert!(matches!(read_xlsx_rows(&evil_sheet), Err(ParseError::Dtd)));
}

#[test]
fn xlsx_keeps_empty_cells_and_inline_strings() {
    let sheet = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>\
        <row r=\"1\"><c r=\"B1\" t=\"inlineStr\"><is><t>x &amp; y</t></is></c><c r=\"C1\"><v>2.5</v></c></row>\
        <row r=\"2\"/><row r=\"3\"><c r=\"A3\"/><c r=\"C3\" t=\"s\"><v>0</v></c></row></sheetData></worksheet>";
    let shared = "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><si><r><t>a&#252;&#x131;</t></r><r><t>&lt;b&gt;</t></r></si></sst>";
    let book = make_zip(&[
        ("xl/sharedStrings.xml", shared.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ]);
    assert_eq!(
        read_xlsx_rows(&book).unwrap(),
        vec![
            vec!["".to_string(), "x & y".into(), "2.5".into()],
            vec!["".to_string(), "".into(), "a\u{fc}\u{131}<b>".into()],
        ]
    );
}

#[test]
fn xlsx_with_undefined_entity_is_an_error() {
    let sheet = "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>&nbsp;</t></is></c></row></sheetData></worksheet>";
    let book = make_zip(&[("xl/worksheets/sheet1.xml", sheet.as_bytes())]);
    assert!(matches!(read_xlsx_rows(&book), Err(ParseError::Xml(_))));
}

#[test]
fn escaped_rsc_payload() {
    let page = "<script>self.__next_f.push([1,\"22:[{\\\"sectorTitles\\\":[{\\\"mainSector\\\":\
        \\\"DİĞER\\\",\\\"normalSector\\\":null},{\\\"mainSector\\\":\\\"İMALAT\\\",\
        \\\"normalSector\\\":[\\\"GIDA\\\",\\\"SAVUNMA\\\"]}]}]\"])</script>";
    let pairs = parse_sector_tree(page);
    let s = |m: &str, o: Option<&str>| (m.to_string(), o.map(str::to_string));
    assert_eq!(
        pairs,
        vec![
            s("DİĞER", None),
            s("İMALAT", None),
            s("İMALAT", Some("GIDA")),
            s("İMALAT", Some("SAVUNMA"))
        ]
    );
    assert!(parse_sector_tree("<html></html>").is_empty());
}

#[test]
fn search_page() {
    let page = r#"x için 1.234 adet sonuç y \"href\":\"/tr/Bildirim/55\" \"href\":\"/tr/Bildirim/55\" \"href\":\"/tr/sirket-bilgileri/ozet/9\" \"href\":\"/tr/other\""#;
    let parsed = parse_search_page(page);
    assert_eq!(parsed.count, Some(1234));
    assert_eq!(
        parsed.links,
        ["/tr/Bildirim/55", "/tr/sirket-bilgileri/ozet/9"]
    );
    assert_eq!(parsed.disclosure_indexes, [55]);
    assert_eq!(parse_search_page("12 results found").count, Some(12));
}
