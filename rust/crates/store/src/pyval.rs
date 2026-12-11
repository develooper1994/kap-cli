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
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().and_then(kapetl_types::int_of_f64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// db.py `_bool`: None stays None, anything else becomes 0/1 by truthiness.
pub fn py_bool(v: &Value) -> Option<i64> {
    if v.is_null() {
        None
    } else {
        Some(i64::from(truthy(v)))
    }
}

/// Binds a JSON value as the matching SQLite type without copying strings.
pub struct P<'a>(pub &'a Value);

impl ToSql for P<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self.0 {
            Value::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            Value::Bool(b) => ToSqlOutput::Borrowed(ValueRef::Integer(i64::from(*b))),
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

/// [`kapetl_types::kap_datetime`] on trimmed text; blank text gives None.
pub fn kap_datetime(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    kapetl_types::kap_datetime(Some(text))
}

/// `kap_datetime` for an optional JSON field (non-strings give None).
pub fn kap_datetime_value(v: &Value) -> Option<String> {
    v.as_str().and_then(kap_datetime)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Expected values are Python's bool(), str(), int() and db.py _bool on the same values.
    #[test]
    fn python_semantics() {
        assert!(!truthy(&json!("")));
        assert!(truthy(&json!("x")));
        assert!(!truthy(&json!(0.0)));
        assert!(!truthy(&json!([])));
        assert_eq!(py_str(&json!(0.25)), "0.25");
        assert_eq!(py_str(&json!(3.0)), "3.0");
        assert_eq!(py_str(&json!(-0.0)), "-0.0");
        assert_eq!(py_str(&json!(7)), "7");
        assert_eq!(py_str(&json!(null)), "None");
        assert_eq!(py_int(&json!(true)), Some(1));
        assert_eq!(py_int(&json!(" 12 ")), Some(12));
        assert_eq!(py_int(&json!("1.5")), None);
        assert_eq!(py_int(&json!(2.9)), Some(2));
        assert_eq!(py_int(&json!([1])), None);
        assert_eq!(py_bool(&json!(false)), Some(0));
        assert_eq!(py_bool(&json!("x")), Some(1));
        assert_eq!(py_bool(&json!(null)), None);
    }
}
