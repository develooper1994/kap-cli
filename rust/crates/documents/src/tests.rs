//! Port of `test_documents.py`.

use super::*;
use crate::pdf::{inflate, pass_with, Limits};
use serde_json::json;
use std::io::Write;

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// Minimal valid one-page PDF with an xref table.
fn build_pdf(content_stream: &[u8], flate: bool, image: bool, font: bool) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
    ];
    let mut resources = if font {
        b"/Font << /F1 5 0 R >>".to_vec()
    } else {
        Vec::new()
    };
    if image {
        resources.extend_from_slice(b" /XObject << /Im0 6 0 R >>");
    }
    let mut page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << ".to_vec();
    page.extend_from_slice(&resources);
    page.extend_from_slice(b" >> /Contents 4 0 R >>");
    objects.push(page);
    let (stream, extra) = if flate {
        (zlib(content_stream), " /Filter /FlateDecode")
    } else {
        (content_stream.to_vec(), "")
    };
    let mut obj = format!("<< /Length {}{} >>\nstream\n", stream.len(), extra).into_bytes();
    obj.extend_from_slice(&stream);
    obj.extend_from_slice(b"\nendstream");
    objects.push(obj);
    objects.push(if font {
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec()
    } else {
        b"null".to_vec()
    });
    objects.push(if image {
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\n\x00\nendstream".to_vec()
    } else {
        b"null".to_vec()
    });
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref
        )
        .as_bytes(),
    );
    out
}

const TEXT_STREAM: &[u8] = b"BT /F1 12 Tf 72 700 Td (Hello \\(KAP\\) world) Tj 0 -14 Td [(Kar) -300 (Pay\\375) 20 <00440061>] TJ ET";
const TURKISH_STREAM: &[u8] =
    b"BT /F1 12 Tf 72 700 Td (K\\342r Pay\\375 Da\\360\\375t\\375m) Tj ET";

fn scanned() -> Vec<u8> {
    build_pdf(b"", false, true, false)
}

fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            z.start_file(*name, opts).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn xlsx_bytes() -> Vec<u8> {
    let sheet = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c></row></sheetData></worksheet>"#;
    let shared = "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><si><t>Toplam Varl\u{131}klar</t></si></sst>";
    make_zip(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/workbook.xml", b"<workbook/>"),
        ("xl/sharedStrings.xml", shared.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet),
    ])
}

fn docx_bytes() -> Vec<u8> {
    let body = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Sorumluluk</w:t></w:r></w:p><w:p><w:r><w:t>Beyan\u{131}</w:t></w:r></w:p></w:body></w:document>";
    make_zip(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", body.as_bytes()),
    ])
}

fn kind(data: &[u8], name: Option<&str>) -> &'static str {
    sniff(data, name).kind
}

fn analyse_simple(content: &[u8], name: Option<&str>, title: Option<&str>) -> Analysis {
    analyse(content, name, title, None, false, 200_000)
}

// ------------------------------------------------------------------ sniff

#[test]
fn sniff_magic_bytes() {
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"%PDF-1.7\n".to_vec(), "pdf"),
        (b"\x89PNG\r\n\x1a\nxxxx".to_vec(), "png"),
        (b"\xff\xd8\xff\xe0xx".to_vec(), "jpeg"),
        (b"II*\x00abcd".to_vec(), "tiff"),
        (b"MM\x00*abcd".to_vec(), "tiff"),
        (b"GIF89a....".to_vec(), "gif"),
        (b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec(), "webp"),
        (
            [b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".as_slice(), &[0u8; 20]].concat(),
            "ole",
        ),
    ];
    for (data, expected) in cases {
        assert_eq!(kind(&data, None), expected);
    }
    assert_eq!(sniff(b"%PDF-1.4", None).mime, "application/pdf");
}

#[test]
fn sniff_ooxml_and_zip() {
    assert_eq!(kind(&xlsx_bytes(), None), "xlsx");
    assert_eq!(kind(&docx_bytes(), None), "docx");
    let plain = make_zip(&[("a.txt", b"x")]);
    assert_eq!(kind(&plain, Some("x.zip")), "zip");
    assert_eq!(kind(&plain, Some("x.xlsx")), "xlsx");
}

#[test]
fn sniff_html_text_extension_other() {
    assert_eq!(kind(b"<html><body><table></table>", Some("a.xls")), "html");
    assert_eq!(kind(b"hello", Some("a.txt")), "text");
    assert_eq!(kind(b"\x00\x01\x02\x03", Some("a.xls")), "ole");
    assert_eq!(kind(b"\x00\x01\x02\x03", None), "other");
    assert_eq!(kind(b"", None), "other");
}

// ------------------------------------------------------------------ PDF

#[test]
fn info_plain_text() {
    let info = pdf_info(&build_pdf(TEXT_STREAM, false, false, true));
    assert_eq!(
        (info.pages, info.has_text, info.scanned, info.images),
        (1, true, false, 0)
    );
    assert!(!info.encrypted);
}

#[test]
fn info_flate_without_font_resource() {
    assert!(pdf_info(&build_pdf(TEXT_STREAM, true, false, false)).has_text);
}

#[test]
fn info_scanned() {
    let info = pdf_info(&scanned());
    assert_eq!(
        (info.pages, info.has_text, info.scanned, info.images),
        (1, false, true, 1)
    );
}

#[test]
fn info_encrypted_flag() {
    let mut data = scanned();
    data.extend_from_slice(b"\ntrailer << /Encrypt 9 0 R >>");
    assert!(pdf_info(&data).encrypted);
}

#[test]
fn garbage_and_truncated() {
    let samples: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"%PDF-1.4\n1 0 obj\n<< /Type /Page".to_vec(),
        b"%PDF-1.4 \x00\xff".repeat(50),
        build_pdf(TEXT_STREAM, false, false, true)[..150].to_vec(),
    ];
    for data in samples {
        let _ = pdf_info(&data);
        for use_lopdf in [false, true] {
            let (_, method) = pdf_text(&data, use_lopdf);
            assert!(["none", "stdlib", "lopdf"].contains(&method));
        }
    }
}

#[test]
fn text_stdlib() {
    let (text, method) = pdf_text(&build_pdf(TEXT_STREAM, false, false, true), false);
    assert_eq!(method, "stdlib");
    assert!(text.contains("Hello (KAP) world"));
    assert!(text.contains("Da"));
}

#[test]
fn text_flate_and_turkish() {
    let (text, method) = pdf_text(&build_pdf(TURKISH_STREAM, true, false, true), false);
    assert_eq!((text.as_str(), method), ("Kâr Payı Dağıtım", "stdlib"));
}

#[test]
fn text_tj_spacing_and_hex() {
    let (text, _) = pdf_text(&build_pdf(TEXT_STREAM, false, false, true), false);
    // -300 kerning becomes a space; hex string 0044 0061 decodes to "Da"
    assert_eq!(text.lines().last().unwrap(), "Kar PayıDa");
}

#[test]
fn text_none_for_scanned() {
    assert_eq!(pdf_text(&scanned(), false), (String::new(), "none"));
    assert_eq!(pdf_text(&scanned(), true), (String::new(), "none"));
}

#[test]
fn text_with_lopdf_enabled_finds_text() {
    let (text, method) = pdf_text(&build_pdf(TEXT_STREAM, false, false, true), true);
    assert!(["lopdf", "stdlib"].contains(&method), "{method}");
    assert!(text.contains("Hello"), "{text:?}");
}

#[test]
fn decompression_bomb_is_capped() {
    let bomb = zlib(&vec![b'A'; 5_000_000]);
    let (out, cut) = inflate(&bomb, 10_000);
    assert_eq!((out.len(), cut), (10_000, true));
    let mut stream = b"BT (x) Tj ET".to_vec();
    stream.extend(std::iter::repeat_n(b' ', 5_000_000));
    let pdf = build_pdf(&stream, true, false, true);
    let lim = Limits {
        stream: 10_000,
        total: 200 * 1024 * 1024,
    };
    let (info, _, truncated) = pass_with(&pdf, lim, true);
    assert!(info.pages >= 1);
    assert!(truncated);
    // the public entry points still work on it
    let _ = pdf_text(&pdf, true);
    assert_eq!(inflate(&bomb, 0).0, Vec::<u8>::new());
}

#[test]
fn damaged_flate_keeps_prefix() {
    let data = zlib(&b"BT (abc) Tj ET ".repeat(200));
    let (out, _) = inflate(&data[..data.len() / 2], 1000);
    assert!(out.starts_with(b"BT (abc)"));
    let mut broken = zlib(&b"BT (abc) Tj ET ".repeat(200));
    let mid = broken.len() / 2;
    broken[mid] ^= 0xff;
    assert!(inflate(&broken, 1000).0.starts_with(b"BT (abc)"));
}

// ------------------------------------------------------------------ OCR

#[test]
fn ocr_missing_tool_reports_reason() {
    let none = |_: &str| None;
    assert_eq!(
        ocr_with(b"x", "png", "tur", &none),
        Err("tesseract not installed".into())
    );
    assert_eq!(
        ocr_with(b"x", "pdf", "tur", &none),
        Err("tesseract not installed".into())
    );
}

#[test]
fn ocr_missing_pdftoppm() {
    let only_tesseract = |n: &str| (n == "tesseract").then(|| PathBuf::from("/x/tesseract"));
    assert_eq!(
        ocr_with(b"x", "pdf", "tur", &only_tesseract),
        Err("pdftoppm not installed".into())
    );
}

#[test]
fn ocr_unsupported_kind() {
    assert!(ocr(b"x", "xlsx", "tur").is_err());
}

// ------------------------------------------------------------------ classify

#[test]
fn classify_each_type() {
    let cases = [
        ("financial_report", "Finansal Rapor"),
        ("activity_report", "Faaliyet Raporu"),
        ("audit_report", "Bağımsız Denetim Raporu"),
        ("responsibility_statement", "Sorumluluk Beyanı"),
        ("portfolio_distribution", "Portföy Dağılım Raporu"),
        ("weekly_report", "Haftalık Rapor"),
        ("dividend", "Kâr Payı Dağıtım Tablosu"),
        ("general_assembly", "Hazır Bulunanlar Listesi"),
        ("capital_change", "Bedelsiz Sermaye Artırımı"),
        ("prospectus", "İzahname"),
        ("fund_info", "Yatırımcı Bilgi Formu"),
        ("governance", "Kurumsal Yönetim Uyum Raporu"),
        ("sustainability", "Sürdürülebilirlik Raporu"),
        ("investor_presentation", "Yatırımcı Sunumu"),
        ("rating", "Derecelendirme Notu"),
        ("material_event", "Özel Durum Açıklaması (Genel)"),
        ("company_info_form", "Şirket Genel Bilgi Formu"),
    ];
    for (key, title) in cases {
        assert_eq!(classify_report(Some(title), None, None), key, "{title}");
    }
    assert_eq!(REPORT_TYPES.len(), 17);
    let keys: std::collections::BTreeSet<_> = REPORT_TYPES.iter().map(|r| r.key).collect();
    let expected: std::collections::BTreeSet<_> = cases.iter().map(|c| c.0).collect();
    assert_eq!(keys, expected);
}

#[test]
fn classify_variants_and_fields() {
    assert_eq!(
        classify_report(Some("KAR PAYI DAĞITIM"), None, None),
        "dividend"
    );
    assert_eq!(classify_report(Some("Temettü"), None, None), "dividend");
    assert_eq!(
        classify_report(None, Some("FINANSAL TABLO"), None),
        "financial_report"
    );
    assert_eq!(
        classify_report(None, None, Some("Denetçi_Raporu.pdf")),
        "audit_report"
    );
    assert_eq!(
        classify_report(None, None, Some("Fon Bilgi Formu.pdf")),
        "fund_info"
    );
    assert_eq!(
        classify_report(Some("Toplantı Tutanağı"), None, None),
        "general_assembly"
    );
    assert_eq!(classify_report(Some("Duyuru"), None, None), "other");
    assert_eq!(classify_report(None, None, None), "other");
}

#[test]
fn classify_precedence() {
    assert_eq!(
        classify_report(Some("Finansal Rapor Sorumluluk Beyanı"), None, None),
        "responsibility_statement"
    );
    assert_eq!(
        classify_report(
            Some("Finansal Tablolar ve Bağımsız Denetim Raporu"),
            None,
            None
        ),
        "audit_report"
    );
    assert_eq!(
        classify_report(Some("Genel Kurul Kâr Payı Dağıtım Önerisi"), None, None),
        "dividend"
    );
    assert_eq!(
        classify_report(Some("Faaliyet Raporu"), None, Some("Finansal Rapor.pdf")),
        "activity_report"
    );
}

// ------------------------------------------------------------------ extractors

#[test]
fn extract_audit_fields() {
    let r = extract_audit(
        "Görüşümüze göre ... olumlu görüş bildirmekteyiz. İşletmenin sürekliliği ile ilgili önemli belirsizlik",
    );
    assert_eq!(
        r.fields,
        json!({"opinion": "olumlu", "going_concern_note": true})
    );
    assert_eq!(r.confidence, "high");
    let cases = [
        ("ŞARTLI GÖRÜŞ", "sartli"),
        ("Olumsuz görüş", "olumsuz"),
        ("Görüş bildirmekten kaçınma", "gorus_bildirmekten_kacinma"),
        ("an unqualified opinion", "olumlu"),
        ("qualified opinion", "sartli"),
        ("adverse opinion", "olumsuz"),
        ("disclaimer of opinion", "gorus_bildirmekten_kacinma"),
    ];
    for (text, opinion) in cases {
        assert_eq!(extract_audit(text).fields["opinion"], opinion, "{text}");
    }
    let empty = extract_audit("lorem ipsum");
    assert_eq!(
        empty.fields,
        json!({"opinion": null, "going_concern_note": false})
    );
    assert_eq!(empty.confidence, "low");
}

#[test]
fn extract_dividend_fields() {
    let text = "Kâr Payı Dağıtım Tablosu\nHisse başına brüt temettü (TL): 1,2500\n\
                Hisse başına net temettü (TL): 1,0625\nToplam brüt kâr payı tutarı: 1.234.567,89 TL\n\
                Kâr payı ödeme tarihi: 15.03.2024";
    let r = extract_dividend(text);
    assert_eq!(
        r.fields,
        json!({"gross_per_share": 1.25, "net_per_share": 1.0625, "total_gross": 1234567.89, "payment_date": "2024-03-15"})
    );
    assert_eq!(r.confidence, "high");
    let r = extract_dividend("Brüt: 0,50\nÖdeme Tarihi: 2 Nisan 2025");
    assert_eq!(
        r.fields,
        json!({"gross_per_share": 0.5, "payment_date": "2025-04-02"})
    );
    assert_eq!(r.confidence, "medium");
    assert_eq!(extract_dividend("nothing here").confidence, "low");
}

#[test]
fn extract_portfolio_fields() {
    let text = "Portföy Dağılım Raporu\nHisse Senedi 62,35%\nDevlet Tahvili %25,10\n\
                Mevduat 12,55 %\nToplam: 1.000.000 TL\nTarih 15.03.2024";
    let r = extract_portfolio(text);
    assert_eq!(
        r.fields["items"],
        json!([
            {"item": "Hisse Senedi", "percent": 62.35},
            {"item": "Devlet Tahvili", "percent": 25.1},
            {"item": "Mevduat", "percent": 12.55}
        ])
    );
    assert_eq!(r.confidence, "high");
    assert_eq!(extract_portfolio("x").fields, json!({"items": []}));
}

#[test]
fn extract_general_assembly_fields() {
    let r =
        extract_assembly("2023 Yılı Olağan Genel Kurul Toplantısı\nToplantı Tarihi: 28.03.2024");
    assert_eq!(
        r.fields,
        json!({"meeting_date": "2024-03-28", "meeting_type": "olagan"})
    );
    let r = extract_assembly("OLAĞANÜSTÜ GENEL KURUL 5 Mayıs 2024 tarihinde");
    assert_eq!(
        r.fields,
        json!({"meeting_date": "2024-05-05", "meeting_type": "olaganustu"})
    );
    assert_eq!(r.confidence, "high");
    assert_eq!(extract_assembly("yok").confidence, "low");
}

#[test]
fn registry_has_required_keys() {
    for key in [
        "audit_report",
        "dividend",
        "portfolio_distribution",
        "general_assembly",
    ] {
        assert!(extractor_for(key).is_some(), "{key}");
    }
    assert!(extractor_for("other").is_none());
}

#[test]
fn iso_date_edge_cases() {
    assert_eq!(
        iso_date("31.02.2024 ve 01/03/2024").as_deref(),
        Some("2024-03-01")
    );
    assert_eq!(iso_date("123.03.2024"), None);
    assert_eq!(iso_date("29 Şubat 2023"), None);
}

#[test]
fn helpers_match_python() {
    assert_eq!(
        fold("İŞLETMENİN Sürekliliği, A.Ş."),
        "isletmenin surekliligi a s"
    );
    assert_eq!(tr_number("29.086.476"), Some(29086476.0));
    assert_eq!(tr_number("(1.234)"), Some(-1234.0));
    assert_eq!(tr_number("-12,5"), Some(-12.5));
    assert_eq!(tr_number("1.5"), Some(1.5));
    assert_eq!(tr_number("--"), None);
    assert_eq!(tr_number("abc"), None);
}

// ------------------------------------------------------------------ analyse

#[test]
fn analyse_scanned_pdf_needs_ocr() {
    let r = analyse_simple(&scanned(), Some("scan.pdf"), Some("Finansal Rapor"));
    assert_eq!(
        (r.kind.as_str(), r.pages, r.scanned, r.needs_ocr, r.has_text),
        ("pdf", Some(1), true, true, false)
    );
    assert_eq!(
        (
            r.text.as_str(),
            r.text_method.as_str(),
            r.report_type.as_str()
        ),
        ("", "none", "financial_report")
    );
}

#[test]
fn analyse_scanned_pdf_with_ocr_reason() {
    let none = |_: &str| None;
    let r = analyse_with(&scanned(), None, None, None, true, 200_000, &none);
    assert!(r.needs_ocr);
    assert!(r.errors.contains(&"tesseract not installed".to_string()));
}

#[test]
fn analyse_text_pdf_with_fields() {
    let stream = b"BT /F1 12 Tf 72 700 Td (Gorusumuze gore olumlu gorus) Tj 0 -14 Td (Isletmenin surekliligi) Tj ET";
    let r = analyse_simple(
        &build_pdf(stream, true, false, true),
        Some("Denetim.pdf"),
        Some("Bağımsız Denetim Raporu"),
    );
    assert_eq!(
        (r.report_type.as_str(), r.needs_ocr, r.has_text),
        ("audit_report", false, true)
    );
    assert_eq!(
        r.fields,
        json!({"opinion": "olumlu", "going_concern_note": true})
    );
    assert_eq!(r.confidence, "high");
}

#[test]
fn analyse_max_chars() {
    let r = analyse(
        &build_pdf(TEXT_STREAM, false, false, true),
        None,
        None,
        None,
        false,
        5,
    );
    assert_eq!(r.text.chars().count(), 5);
}

#[test]
fn analyse_xlsx_docx_html_text_images() {
    assert!(analyse_simple(&xlsx_bytes(), None, None)
        .text
        .contains("Toplam Varlıklar 42"));
    let r = analyse_simple(&docx_bytes(), Some("x.docx"), None);
    assert_eq!(
        (r.kind.as_str(), r.text.as_str(), r.report_type.as_str()),
        ("docx", "Sorumluluk\nBeyanı", "other")
    );
    let html = "<html><table><tr><td>Hisse</td><td>%60</td></tr><tr><td>Tahvil</td><td>%40</td></tr></table>";
    let r = analyse_simple(
        html.as_bytes(),
        Some("a.xls"),
        Some("Portföy Dağılım Raporu"),
    );
    assert_eq!(
        (r.kind.as_str(), r.text.as_str()),
        ("html", "Hisse %60\nTahvil %40")
    );
    let percents: Vec<f64> = r.fields["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["percent"].as_f64().unwrap())
        .collect();
    assert_eq!(percents, vec![60.0, 40.0]);
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0u8; 20]].concat();
    let r = analyse_simple(&png, None, None);
    assert_eq!((r.kind.as_str(), r.needs_ocr), ("png", true));
}

#[test]
fn analyse_html_script_style_entities() {
    let html = "<html><head><style>p{color:red}</style><script>var a = '<b>';</script></head>\
                <body><p>A &amp; B &lt; C</p><!-- hidden --><p>x &lt; y</p></body></html>";
    let r = analyse_simple(html.as_bytes(), None, None);
    assert_eq!(r.text, "A & B < C\nx < y");
}

#[test]
fn analyse_never_panics() {
    let all_bytes: Vec<u8> = (0..=255u8).cycle().take(1024).collect();
    let samples: Vec<&[u8]> = vec![
        b"",
        b"%PDF-1.4 garbage",
        b"PK\x03\x04broken",
        b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
        b"\xff\xd8\xff",
        &all_bytes,
    ];
    for data in samples {
        let r = analyse_simple(data, Some("weird.bin"), None);
        let _ = r.errors;
    }
    assert_eq!(
        analyse_simple(b"PK\x03\x04broken", Some("a.xlsx"), None).text,
        ""
    );
}

#[test]
fn analyse_dtd_rejected() {
    let evil = make_zip(&[(
        "word/document.xml",
        b"<!DOCTYPE x [<!ENTITY a \"b\">]><x>&a;</x>",
    )]);
    let r = analyse_simple(&evil, Some("a.docx"), None);
    assert_eq!(r.kind, "docx");
    assert!(!r.errors.is_empty());
}

#[test]
fn analysis_serialises_python_keys() {
    let v = serde_json::to_value(analyse_simple(b"hello", Some("a.txt"), None)).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "confidence",
            "errors",
            "fields",
            "has_text",
            "kind",
            "mime",
            "needs_ocr",
            "pages",
            "report_type",
            "scanned",
            "text",
            "text_method"
        ]
    );
}

#[test]
fn office_text_resolves_entity_references() {
    let sheet = br#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>K&amp;Z</t></is></c></row></sheetData></worksheet>"#;
    let shared = b"<sst><si><t>A&#x15F;&lt;1&gt;</t></si></sst>";
    let book = make_zip(&[
        ("xl/sharedStrings.xml", shared),
        ("xl/worksheets/sheet1.xml", sheet),
    ]);
    assert_eq!(office::xlsx_text(&book).unwrap(), "A\u{15f}<1> K&Z");
    let body = b"<w:document xmlns:w=\"w\"><w:body><w:p><w:r><w:t>Kar &amp; Zarar&#33;</w:t></w:r></w:p></w:body></w:document>";
    let doc = make_zip(&[("word/document.xml", body)]);
    assert_eq!(office::ooxml_text(&doc, "word/").unwrap(), "Kar & Zarar!");
}
