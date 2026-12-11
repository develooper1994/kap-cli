//! Print rows as an aligned table, JSON, JSON lines or CSV.

use std::io::{self, Write};

use serde_json::{Map, Value};

pub type Row = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Table,
    Json,
    Jsonl,
    Csv,
}

pub fn write_rows(out: &mut impl Write, rows: &[Row], format: Format) -> io::Result<()> {
    match format {
        Format::Json => {
            serde_json::to_writer_pretty(&mut *out, rows)?;
            writeln!(out)
        }
        Format::Jsonl => {
            for row in rows {
                serde_json::to_writer(&mut *out, row)?;
                writeln!(out)?;
            }
            Ok(())
        }
        Format::Csv => {
            let Some(first) = rows.first() else {
                return Ok(());
            };
            let mut writer = csv::Writer::from_writer(&mut *out);
            writer.write_record(first.keys())?;
            for row in rows {
                writer.write_record(first.keys().map(|k| csv_cell(row.get(k))))?;
            }
            writer.flush()
        }
        Format::Table => {
            let Some(first) = rows.first() else {
                return writeln!(out, "(no rows)");
            };
            let columns: Vec<&String> = first.keys().collect();
            let cells: Vec<Vec<String>> = rows
                .iter()
                .map(|r| columns.iter().map(|c| cell(r.get(*c))).collect())
                .collect();
            let widths: Vec<usize> = columns
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    cells
                        .iter()
                        .map(|r| r[i].chars().count())
                        .max()
                        .unwrap_or(0)
                        .max(c.chars().count())
                })
                .collect();
            let header: Vec<String> = columns
                .iter()
                .zip(&widths)
                .map(|(c, w)| pad(c, *w, false))
                .collect();
            writeln!(out, "{}", header.join("  ").trim_end())?;
            for row in &cells {
                let line: Vec<String> = row
                    .iter()
                    .zip(&widths)
                    .map(|(v, w)| pad(v, *w, numeric(v)))
                    .collect();
                writeln!(out, "{}", line.join("  ").trim_end())?;
            }
            Ok(())
        }
    }
}

fn pad(text: &str, width: usize, right: bool) -> String {
    let fill = " ".repeat(width.saturating_sub(text.chars().count()));
    if right {
        format!("{fill}{text}")
    } else {
        format!("{text}{fill}")
    }
}

fn csv_cell(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Table cell: thousands with dots, small numbers with a decimal comma, text cut to 70.
pub fn cell(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.to_string(),
        Some(Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            #[expect(clippy::float_cmp, reason = "exact test for a whole number")]
            let whole = f == f.trunc();
            if f.abs() >= 1000.0 || whole {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "`as` saturates, as wanted for display"
                )]
                let n = f.round() as i64;
                group_thousands(n)
            } else {
                format!("{:.4}", f)
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .replace('.', ",")
            }
        }
        Some(Value::String(s)) => s
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(70)
            .collect(),
        Some(other) => other.to_string(),
    }
}

fn group_thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn numeric(text: &str) -> bool {
    let t = text.trim_start_matches('-');
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cells() {
        assert_eq!(cell(Some(&json!(1234567.0))), "1.234.567");
        assert_eq!(cell(Some(&json!(-1500.4))), "-1.500");
        assert_eq!(cell(Some(&json!(0.125))), "0,125");
        assert_eq!(cell(Some(&json!("a   b\nc"))), "a b c");
        assert_eq!(cell(Some(&Value::Null)), "");
    }

    #[test]
    fn table_and_csv() {
        let rows: Vec<Row> = vec![
            json!({"code": "ASELS", "value": 1500.0})
                .as_object()
                .unwrap()
                .clone(),
            json!({"code": "THYAO", "value": null})
                .as_object()
                .unwrap()
                .clone(),
        ];
        let mut buf = Vec::new();
        write_rows(&mut buf, &rows, Format::Table).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.starts_with("code   value"));
        assert!(text.contains("ASELS  1.500"));
        let mut buf = Vec::new();
        write_rows(&mut buf, &rows, Format::Csv).unwrap();
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "code,value\nASELS,1500.0\nTHYAO,\n"
        );
    }
}
