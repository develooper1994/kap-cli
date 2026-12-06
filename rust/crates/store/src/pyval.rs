//! Helpers that reproduce the Python truthiness / `str()` / `int()` semantics of db.py on JSON values.

use rusqlite::types::{ToSqlOutput, ValueRef};
use rusqlite::ToSql;
use serde_json::Value;

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `a or b`.
pub fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) {
        a
    } else {
        b
    }
}

/// Python `str(value)`.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if n.is_f64() {
                let f = n.as_f64().unwrap();
                if f.fract() == 0.0 && f.abs() < 1e16 {
                    format!("{f:.1}")
                } else {
                    f.to_string()
                }
            } else {
                n.to_string()
            }
        }
        other => other.to_string(),
    }
}

/// Python `int(value)` that yields None on failure (the db.py `_int`).
pub fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(*b as i64),
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// db.py `_bool`: None stays None, anything else becomes 0/1 by truthiness.
pub fn py_bool(v: &Value) -> Option<i64> {
    if v.is_null() {
        None
    } else {
        Some(truthy(v) as i64)
    }
}

/// Binds a JSON value as the matching SQLite type without copying strings.
pub struct P<'a>(pub &'a Value);

impl ToSql for P<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self.0 {
            Value::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            Value::Bool(b) => ToSqlOutput::Borrowed(ValueRef::Integer(*b as i64)),
            Value::Number(n) => match n.as_i64() {
                Some(i) => ToSqlOutput::Borrowed(ValueRef::Integer(i)),
                None => ToSqlOutput::Borrowed(ValueRef::Real(n.as_f64().unwrap_or(f64::NAN))),
            },
            Value::String(s) => ToSqlOutput::Borrowed(ValueRef::Text(s.as_bytes())),
            other => ToSqlOutput::Owned(rusqlite::types::Value::Text(other.to_string())),
        })
    }
}

/// Compact JSON like `json.dumps(value, ensure_ascii=False, separators=(",", ":"))`.
pub fn json_text(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

/// Python `kap_datetime` (parse.py), duplicated on purpose to avoid depending on kapetl-parse.
pub fn kap_datetime(text: &str) -> Option<String> {
    use chrono::{NaiveDate, NaiveDateTime};
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    const DATETIME: [&str; 5] = [
        "%d.%m.%Y %H:%M:%S",
        "%Y.%m.%d %H:%M:%S",
        "%d-%m-%Y %H:%M:%S",
        "%d/%m/%Y %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ];
    const DATE: [&str; 3] = ["%d.%m.%Y", "%Y-%m-%d", "%Y/%m/%d"];
    // same order as the Python list: the date-only "%d.%m.%Y" sits between the datetimes,
    // but the formats do not overlap so the order does not change the result
    for f in DATETIME {
        if let Ok(d) = NaiveDateTime::parse_from_str(text, f) {
            return Some(d.format("%Y-%m-%d %H:%M:%S").to_string());
        }
    }
    for f in DATE {
        if let Ok(d) = NaiveDate::parse_from_str(text, f) {
            return Some(format!("{} 00:00:00", d.format("%Y-%m-%d")));
        }
    }
    Some(text.to_string())
}

/// `kap_datetime` for an optional JSON field (non-strings give None).
pub fn kap_datetime_value(v: &Value) -> Option<String> {
    v.as_str().and_then(kap_datetime)
}
