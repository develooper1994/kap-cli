//! Minimal XLSX reader (zip + quick-xml) and the parsers built on it.

use crate::text::{kap_datetime, scale_of, tr_number};
use crate::ParseError;
use kapetl_types::{GroupMember, ItemRecord};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use std::io::{Cursor, Read};

fn xml_err(e: impl std::fmt::Display) -> ParseError {
    ParseError::Xml(e.to_string())
}

/// Reject XML that carries a DTD (entity expansion and external entities need one).
fn check_safe(data: &[u8]) -> Result<(), ParseError> {
    let head = &data[..data.len().min(4096)];
    let has = |hay: &[u8], needle: &[u8]| {
        hay.windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
    };
    if has(head, b"<!DOCTYPE") || has(data, b"<!ENTITY") {
        return Err(ParseError::Dtd);
    }
    Ok(())
}

fn read_part(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Option<Vec<u8>>, ParseError> {
    match zip.by_name(name) {
        Ok(mut f) => {
            let mut buf = Vec::with_capacity(f.size() as usize);
            f.read_to_end(&mut buf)?;
            Ok(Some(buf))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn shared_strings(data: &[u8]) -> Result<Vec<String>, ParseError> {
    check_safe(data)?;
    let mut reader = Reader::from_reader(data);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let (mut in_si, mut in_t) = (false, false);
    let mut cur = String::new();
    loop {
        match reader.read_event_into(&mut buf).map_err(xml_err)? {
            Event::Start(e) => match e.local_name().as_ref() {
                b"si" => {
                    in_si = true;
                    cur.clear();
                }
                b"t" if in_si => in_t = true,
                _ => {}
            },
            Event::Empty(e) => {
                if e.local_name().as_ref() == b"si" {
                    out.push(String::new());
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"si" => {
                    in_si = false;
                    in_t = false;
                    out.push(std::mem::take(&mut cur));
                }
                b"t" => in_t = false,
                _ => {}
            },
            Event::Text(t) if in_t => cur.push_str(&t.unescape().map_err(xml_err)?),
            Event::CData(t) if in_t => cur.push_str(&String::from_utf8_lossy(&t)),
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn column_index(cell_ref: &str) -> Option<usize> {
    let letters = cell_ref.bytes().take_while(u8::is_ascii_uppercase);
    let mut col = 0usize;
    let mut any = false;
    for c in letters {
        any = true;
        col = col.checked_mul(26)?.checked_add((c - b'A' + 1) as usize)?;
    }
    any.then_some(col)
}

struct Cell {
    col: usize,
    kind: Option<String>,
    v: Option<String>,
    inline: String,
}

/// First sheet (`xl/worksheets/sheet1.xml`) of an XLSX file as string rows. Empty cells are
/// `""`, rows without any cell are dropped, shared and inline strings are resolved and other
/// cells keep their stored text. XML with a DOCTYPE/ENTITY declaration is rejected.
pub fn read_xlsx_rows(content: &[u8]) -> Result<Vec<Vec<String>>, ParseError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(content))?;
    let shared = match read_part(&mut zip, "xl/sharedStrings.xml")? {
        Some(data) => shared_strings(&data)?,
        None => Vec::new(),
    };
    let sheet = read_part(&mut zip, "xl/worksheets/sheet1.xml")?
        .ok_or(ParseError::Missing("xl/worksheets/sheet1.xml"))?;
    check_safe(&sheet)?;

    let mut st = SheetState {
        shared: &shared,
        ..Default::default()
    };
    let mut reader = Reader::from_reader(&sheet[..]);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).map_err(xml_err)? {
            Event::Start(e) => st.start(&e)?,
            Event::Empty(e) => {
                st.start(&e)?;
                st.end(e.local_name().as_ref())?;
            }
            Event::End(e) => st.end(e.local_name().as_ref())?,
            Event::Text(t) => {
                if let Some(c) = st.cell.as_mut() {
                    if st.in_v {
                        c.v.get_or_insert_with(String::new)
                            .push_str(&t.unescape().map_err(xml_err)?);
                    } else if st.in_t {
                        c.inline.push_str(&t.unescape().map_err(xml_err)?);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(st.rows)
}

#[derive(Default)]
struct SheetState<'a> {
    shared: &'a [String],
    rows: Vec<Vec<String>>,
    cells: Vec<Option<String>>,
    in_row: bool,
    cell: Option<Cell>,
    in_v: bool,
    in_t: bool,
    last_col: usize,
}

impl SheetState<'_> {
    fn start(&mut self, e: &quick_xml::events::BytesStart) -> Result<(), ParseError> {
        match e.local_name().as_ref() {
            b"row" => {
                self.in_row = true;
                self.cells.clear();
                self.last_col = 0;
            }
            b"c" if self.in_row => {
                let mut r = None;
                let mut kind = None;
                for a in e.attributes().flatten() {
                    match a.key.local_name().as_ref() {
                        b"r" => r = Some(a.unescape_value().map_err(xml_err)?.into_owned()),
                        b"t" => kind = Some(a.unescape_value().map_err(xml_err)?.into_owned()),
                        _ => {}
                    }
                }
                let col = r
                    .as_deref()
                    .and_then(column_index)
                    .unwrap_or(self.last_col + 1);
                self.last_col = col;
                self.cell = Some(Cell {
                    col,
                    kind,
                    v: None,
                    inline: String::new(),
                });
            }
            b"v" => {
                if let Some(c) = self.cell.as_mut() {
                    self.in_v = true;
                    c.v.get_or_insert_with(String::new);
                }
            }
            b"t" if self.cell.is_some() => self.in_t = true,
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &[u8]) -> Result<(), ParseError> {
        match name {
            b"c" => {
                if let Some(cell) = self.cell.take() {
                    let text = match (cell.kind.as_deref(), cell.v) {
                        (Some("s"), Some(v)) => {
                            let idx: usize = v.trim().parse().map_err(|_| {
                                ParseError::Value(format!("shared string index {v:?}"))
                            })?;
                            self.shared.get(idx).cloned().ok_or_else(|| {
                                ParseError::Value(format!("shared string index {idx} out of range"))
                            })?
                        }
                        (Some("inlineStr"), _) => cell.inline,
                        (_, v) => v.unwrap_or_default(),
                    };
                    if cell.col > (1 << 20) {
                        return Err(ParseError::Value("column out of range".into()));
                    }
                    if self.cells.len() < cell.col {
                        self.cells.resize(cell.col, None);
                    }
                    self.cells[cell.col - 1] = Some(text);
                }
                self.in_v = false;
                self.in_t = false;
            }
            b"v" => self.in_v = false,
            b"t" => self.in_t = false,
            b"row" => {
                if self.cells.iter().any(Option::is_some) {
                    self.rows.push(
                        self.cells
                            .iter()
                            .map(|c| c.clone().unwrap_or_default())
                            .collect(),
                    );
                }
                self.in_row = false;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Python `int(float(text))`.
fn int_of_float(text: &str) -> Result<i64, ParseError> {
    text.trim()
        .parse::<f64>()
        .map(|f| f as i64)
        .map_err(|_| ParseError::Value(format!("could not convert {text:?} to a number")))
}

/// Parse a compareItems XLSX into one [`ItemRecord`] per (disclosure row, item column).
///
/// `item_labels` maps the column label back to item ids. Returns an empty list when no
/// `Bildirim ID` / `Disclosure ID` header row exists.
pub fn parse_item_export(
    content: &[u8],
    item_labels: Option<&HashMap<String, String>>,
) -> Result<Vec<ItemRecord>, ParseError> {
    let rows = read_xlsx_rows(content)?;
    let Some(header_at) = rows
        .iter()
        .position(|r| r.len() > 2 && (r[1] == "Bildirim ID" || r[1] == "Disclosure ID"))
    else {
        return Ok(Vec::new());
    };
    let header = &rows[header_at];
    const FIXED: usize = 8;
    let mut records = Vec::new();
    for row in &rows[header_at + 1..] {
        if row.len() <= FIXED || row[1].is_empty() {
            continue;
        }
        let (currency, scale) = scale_of(&row[6]);
        let disclosure_index = int_of_float(&row[1])?;
        let year = int_of_float(&row[3])?;
        let period = int_of_float(&row[4])?;
        let publish_time = kap_datetime(Some(&row[2]));
        for (position, label) in header.iter().enumerate().skip(FIXED) {
            let text = row.get(position).map(String::as_str).unwrap_or("");
            records.push(ItemRecord {
                company_title: row[0].clone(),
                disclosure_index,
                publish_time: publish_time.clone(),
                year,
                period,
                consolidation: row[5].clone(),
                currency: currency.clone(),
                scale,
                layout: row[7].clone(),
                item_label: label.clone(),
                item_id: item_labels.and_then(|m| m.get(label)).cloned(),
                value: tr_number(text),
                text: if text.is_empty() {
                    None
                } else {
                    Some(text.to_string())
                },
            });
        }
    }
    Ok(records)
}

/// Parse the indices/sectors/markets XLSX into `(group, position, code, title)`.
///
/// The sheet is a sequence of blocks: a group name row, a header row (`Sıra`, `Kod`,
/// `Unvan`), then member rows, or `Kayıt Bulunamadı` when empty.
pub fn parse_group_list(content: &[u8]) -> Result<Vec<GroupMember>, ParseError> {
    let rows = read_xlsx_rows(content)?;
    let mut group: Option<String> = None;
    let mut members = Vec::new();
    for row in rows.iter().skip(1) {
        let cells: Vec<&str> = row.iter().map(|c| c.trim()).collect();
        let filled = cells.iter().filter(|c| !c.is_empty()).count();
        if filled == 0 {
            continue;
        }
        let first = cells[0];
        if filled == 1 && !first.is_empty() {
            let stripped: String = first.chars().filter(|&c| c != '.').collect();
            let digits = !stripped.is_empty() && stripped.chars().all(|c| c.is_ascii_digit());
            if !digits {
                if first != "Kayıt Bulunamadı" && first != "No Records Found" {
                    group = Some(first.to_string());
                }
                continue;
            }
        }
        if matches!(first, "Sıra" | "No" | "Order") {
            continue;
        }
        if let Some(group) = &group {
            if cells.len() >= 3 && !cells[1].is_empty() {
                let position = if first.is_empty() {
                    None
                } else {
                    Some(int_of_float(first)?)
                };
                members.push((
                    group.clone(),
                    position,
                    cells[1].to_string(),
                    cells[2].to_string(),
                ));
            }
        }
    }
    Ok(members)
}
