//! Sector tree and full-text search page parsers.

use regex::Regex;
use std::sync::LazyLock;

/// Main sectors and their sub-sectors from the `/tr/Sektorler` page.
///
/// The page embeds `"sectorTitles":[{"mainSector": ..., "normalSector": [...]}]` in its
/// server-rendered payload, escaped inside a JS string. Returns `(main_sector, sub_sector)`
/// pairs in page order; the main sector alone is `(main, None)`.
pub fn parse_sector_tree(text: &str) -> Vec<(String, Option<String>)> {
    let Some(marker) = text.find("sectorTitles") else {
        return Vec::new();
    };
    let Some(start) = text[marker..].find('[').map(|i| marker + i) else {
        return Vec::new();
    };
    let mut depth = 0i64;
    let mut end = None;
    for (offset, byte) in text.as_bytes()[start..].iter().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + offset + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end) = end else { return Vec::new() };
    let mut chunk = std::borrow::Cow::Borrowed(&text[start..end]);
    if chunk.contains("\\\"") {
        chunk = chunk.replace("\\\\", "\\").replace("\\\"", "\"").into();
    }
    let Ok(serde_json::Value::Array(entries)) = serde_json::from_str::<serde_json::Value>(&chunk)
    else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for entry in entries {
        let Some(main) = entry
            .get("mainSector")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        pairs.push((main.to_string(), None));
        if let Some(subs) = entry.get("normalSector").and_then(|v| v.as_array()) {
            pairs.extend(
                subs.iter()
                    .filter_map(|s| s.as_str())
                    .map(|s| (main.to_string(), Some(s.to_string()))),
            );
        }
    }
    pairs
}

/// Result of [`parse_search_page`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchPage {
    /// Total number of results the page reports.
    pub count: Option<i64>,
    /// De-duplicated `/tr|en/Bildirim|sirket-bilgileri|fon-bilgileri/...` links, page order.
    pub links: Vec<String>,
    /// Disclosure indexes taken from the `/Bildirim/<n>` links.
    pub disclosure_indexes: Vec<i64>,
}

static SEARCH_COUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"için ([\d.]+) adet sonuç|([\d.,]+) results? (?:found|for)").unwrap()
});
static SEARCH_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\\"href\\":\\"(/(?:tr|en)/[^"\\]+)\\""#).unwrap());
static BILDIRIM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/Bildirim/(\d+)").unwrap());

/// Extract the result count and result links from a full-text search page.
pub fn parse_search_page(text: &str) -> SearchPage {
    let count = SEARCH_COUNT.captures(text).and_then(|m| {
        let raw = m.get(1).or_else(|| m.get(2))?.as_str();
        raw.replace(['.', ','], "").parse().ok()
    });
    let mut links: Vec<String> = Vec::new();
    for m in SEARCH_LINK.captures_iter(text) {
        let link = &m[1];
        if (link.contains("/Bildirim/")
            || link.contains("/sirket-bilgileri/")
            || link.contains("/fon-bilgileri/"))
            && !links.iter().any(|l| l == link)
        {
            links.push(link.to_string());
        }
    }
    let joined = links.join(" ");
    let disclosure_indexes = BILDIRIM
        .captures_iter(&joined)
        .filter_map(|m| m[1].parse().ok())
        .collect();
    SearchPage {
        count,
        links,
        disclosure_indexes,
    }
}
