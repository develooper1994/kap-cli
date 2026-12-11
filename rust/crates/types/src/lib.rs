//! Data shared between the parser, the store and the pipeline.
//!
//! Part of [kapetl](https://github.com/develooper1994/kap-cli). Its Rust API serves the `kapetl`
//! command and Python package and may change in any release; the stable interfaces are the
//! command line, the database schema and the Python API (README, "Kararlılık").

use serde::Serialize;

mod datetime;
pub use datetime::kap_datetime;

/// Python `int(f)` for a float: the value truncated toward zero, or None where Python raises
/// (NaN, infinity, a value outside `i64`).
pub fn int_of_f64(f: f64) -> Option<i64> {
    // 2^63 is exact in f64; every finite value in [-2^63, 2^63) truncates into i64.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if !(f.is_finite() && (-LIMIT..LIMIT).contains(&f)) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the range is checked above"
    )]
    let n = f.trunc() as i64;
    Some(n)
}

/// Header facts of one statement file (`kapetl_parse::parse_statement`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatementMeta {
    pub company_title: Option<String>,
    /// ISO "YYYY-MM-DD HH:MM:SS" (see [`kap_datetime`]).
    pub publish_time: Option<String>,
    pub disclosure_type: Option<String>,
    pub year: Option<i64>,
    pub period: Option<i64>,
    pub currency: Option<String>,
    pub scale: Option<i64>,
    pub currency_text: Option<String>,
    pub consolidation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatementValue {
    /// col-order-class number as text, e.g. "4".
    pub column: String,
    pub column_label: Option<String>,
    pub value: Option<f64>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatementRow {
    pub role: String,
    /// balance_sheet, income_statement, comprehensive_income, cash_flow,
    /// equity_changes, off_balance_sheet or other.
    pub kind: String,
    pub order: i64,
    pub label: String,
    pub label_class: Option<String>,
    #[serde(rename = "abstract")]
    pub is_abstract: bool,
    pub footnote: Option<String>,
    pub values: Vec<StatementValue>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ParsedStatement {
    pub meta: StatementMeta,
    pub rows: Vec<StatementRow>,
}

/// One cell of a compareItems XLSX (`kapetl_parse::parse_item_export`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ItemRecord {
    pub company_title: String,
    pub disclosure_index: i64,
    pub publish_time: Option<String>,
    pub year: i64,
    pub period: i64,
    pub consolidation: String,
    pub currency: Option<String>,
    pub scale: Option<i64>,
    pub layout: String,
    pub item_label: String,
    pub item_id: Option<String>,
    pub value: Option<f64>,
    pub text: Option<String>,
}

/// (group name, position, stock code, title) from the indices/sectors/markets XLSX.
pub type GroupMember = (String, Option<i64>, String, String);

#[cfg(test)]
mod int_tests {
    use super::int_of_f64;

    #[test]
    fn int_of_f64_is_python_int() {
        assert_eq!(int_of_f64(2.9), Some(2));
        assert_eq!(int_of_f64(-2.9), Some(-2));
        assert_eq!(int_of_f64(-9_223_372_036_854_775_808.0), Some(i64::MIN));
        for bad in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            9_223_372_036_854_775_808.0,
            1e300,
        ] {
            assert_eq!(int_of_f64(bad), None, "{bad}");
        }
    }
}
