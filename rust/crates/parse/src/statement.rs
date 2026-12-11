//! Statement XLS (HTML) parser: a hand-written byte tokenizer (memchr) driving the same
//! state machine as `_StatementParser` in `kapetl/parse.py`.

use crate::text::{collapse_ws, kap_datetime, scale_of, tr_number, unescape};
use kapetl_types::{ParsedStatement, StatementMeta, StatementRow, StatementValue};
use regex::Regex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

static TBL_ROLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"tbl_(\w+_role_\d+)").unwrap());
static ROW_CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\w+_role_\d+)-row-(\d+)").unwrap());
static ROLE6: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_role_(\d{6})").unwrap());
static ROLE3: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_role_(\d{3})").unwrap());

static H1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<h1[^>]*>([^<]+)</h1>").unwrap());
static PUBLISH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:Gönderim Tarihi|Sending Date)\s*:\s*([0-9./: -]+)").unwrap());
static DISCLOSURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:Bildirim Tipi|Disclosure Type)\s*:\s*(\w+)").unwrap());
static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:Yıl|Year)\s*:\s*(\d{4})").unwrap());
static PERIOD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:Periyot|Period)\s*:\s*(\d)").unwrap());

/// Statement type from the role: `210xxx` balance sheet (`2105xx` off-balance-sheet items of
/// banks), `310/320` income, `410/420` comprehensive income, `510/520` cash flow,
/// `610` equity changes; anything else (or `None`) is `"other"`.
pub fn statement_kind(role: Option<&str>) -> &'static str {
    let role = role.unwrap_or("");
    let Some(m) = ROLE6.captures(role).or_else(|| ROLE3.captures(role)) else {
        return "other";
    };
    let code = &m[1];
    if code.starts_with("2105") {
        return "off_balance_sheet";
    }
    match &code[..3] {
        "210" => "balance_sheet",
        "310" | "320" => "income_statement",
        "410" | "420" => "comprehensive_income",
        "510" | "520" => "cash_flow",
        "610" => "equity_changes",
        _ => "other",
    }
}

// --- tokenizer ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Table,
    Tr,
    Td,
    Div,
    Br,
    /// script / style: raw-text elements
    Raw,
    Other,
}

fn classify(name: &[u8]) -> Tag {
    let is = |s: &str| name.eq_ignore_ascii_case(s.as_bytes());
    match name.len() {
        2 if is("tr") => Tag::Tr,
        2 if is("td") => Tag::Td,
        2 if is("br") => Tag::Br,
        3 if is("div") => Tag::Div,
        5 if is("table") => Tag::Table,
        5 if is("style") => Tag::Raw,
        6 if is("script") => Tag::Raw,
        _ => Tag::Other,
    }
}

#[derive(Default)]
struct Attrs<'a> {
    class: Option<Cow<'a, str>>,
    colspan: Option<Cow<'a, str>>,
    /// `Some(None)` = attribute present without value.
    title: Option<Option<Cow<'a, str>>>,
}

#[inline]
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// Scan the attributes of a start tag whose name ended at `pos`. Returns the position after
/// the closing `>` and whether the tag was self-closing (`/>`).
fn scan_tag<'a>(html: &'a str, mut pos: usize, want: bool, attrs: &mut Attrs<'a>) -> (usize, bool) {
    let b = html.as_bytes();
    let n = b.len();
    loop {
        // skip whitespace and stray slashes
        let mut self_closing = false;
        while pos < n && (is_ws(b[pos]) || b[pos] == b'/') {
            self_closing = b[pos] == b'/';
            pos += 1;
        }
        if pos >= n {
            return (n, false);
        }
        if b[pos] == b'>' {
            return (pos + 1, self_closing);
        }
        // attribute name
        let name_start = pos;
        pos += 1;
        while pos < n && !is_ws(b[pos]) && !matches!(b[pos], b'/' | b'=' | b'>') {
            pos += 1;
        }
        let name = &b[name_start..pos];
        // optional "= value"
        let mut look = pos;
        while look < n && is_ws(b[look]) {
            look += 1;
        }
        let mut value: Option<&'a str> = None;
        if look < n && b[look] == b'=' {
            while look < n && b[look] == b'=' {
                look += 1;
            }
            while look < n && is_ws(b[look]) {
                look += 1;
            }
            if look < n && (b[look] == b'"' || b[look] == b'\'') {
                let quote = b[look];
                match memchr::memchr(quote, &b[look + 1..]) {
                    Some(end) => {
                        value = Some(&html[look + 1..look + 1 + end]);
                        pos = look + 1 + end + 1;
                    }
                    None => return (n, false),
                }
            } else {
                let start = look;
                while look < n && !is_ws(b[look]) && b[look] != b'>' {
                    look += 1;
                }
                value = Some(&html[start..look]);
                pos = look;
            }
        }
        if want {
            if name.eq_ignore_ascii_case(b"class") {
                attrs.class = value.map(unescape);
            } else if name.eq_ignore_ascii_case(b"colspan") {
                attrs.colspan = value.map(unescape);
            } else if name.eq_ignore_ascii_case(b"title") {
                attrs.title = Some(value.map(unescape));
            }
        }
    }
}

// --- state machine -----------------------------------------------------------------------

enum Kind {
    Header {
        start: usize,
        span: usize,
        dim: Option<String>,
    },
    MetaKey,
    MetaVal(String),
    Footnote,
    Value,
    Label,
    LabelDone,
}

struct RowB {
    role: usize,
    order: i64,
    is_abstract: bool,
    label: Option<String>,
    label_class: Option<String>,
    footnote: Option<String>,
    values: Vec<ValB>,
}

struct ValB {
    key: String,
    raw: Option<String>,
    text: String,
}

#[derive(Default)]
struct Parser {
    meta: Vec<(String, String)>,
    rows: Vec<RowB>,
    roles: Vec<String>,
    grid: HashMap<(usize, usize), Vec<String>>,
    dims: HashMap<usize, HashMap<String, String>>,
    role: Option<usize>,
    row: Option<RowB>,
    hrow: Option<usize>,
    cap: Option<Kind>,
    buf: String,
    header_title: Option<String>,
}

fn first_digits_after<'a>(cls: &'a str, prefix: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(off) = cls[from..].find(prefix) {
        let start = from + off + prefix.len();
        let len = cls[start..].bytes().take_while(u8::is_ascii_digit).count();
        if len > 0 {
            return Some(&cls[start..start + len]);
        }
        from = start;
    }
    None
}

impl Parser {
    fn intern_role(&mut self, role: &str) -> usize {
        if let Some(i) = self.roles.iter().position(|r| r == role) {
            return i;
        }
        self.roles.push(role.to_string());
        self.roles.len() - 1
    }

    fn set_capture(&mut self, kind: Kind) {
        self.buf.clear();
        self.cap = Some(kind);
    }

    fn start(&mut self, tag: Tag, a: &Attrs) {
        let cls = a.class.as_deref().unwrap_or("");
        match tag {
            Tag::Table => {
                if cls.contains("tbl_") {
                    if let Some(m) = TBL_ROLE.captures(cls) {
                        let id = self.intern_role(&m[1]);
                        self.role = Some(id);
                    }
                }
                if let Some(row) = self.row.as_mut() {
                    if row.label.is_none() && cls.contains("taxonomy-title-panel") {
                        row.label_class =
                            Some(cls.replace("taxonomy-title-panel", "").trim().to_string());
                        self.set_capture(Kind::Label);
                    }
                }
            }
            Tag::Tr => {
                let m = if cls.contains("-row-") {
                    ROW_CLASS.captures(cls)
                } else {
                    None
                };
                if let Some(m) = m {
                    let id = self.intern_role(&m[1]);
                    self.role = Some(id);
                    self.hrow = None;
                    self.row = Some(RowB {
                        role: id,
                        order: m[2].parse().unwrap_or(0),
                        is_abstract: cls.contains("abstract-row"),
                        label: None,
                        label_class: None,
                        footnote: None,
                        values: Vec::new(),
                    });
                } else if self.row.is_none() && self.role.is_some() {
                    self.hrow = Some(0);
                }
            }
            Tag::Td => {
                if matches!(self.cap, Some(Kind::Label) | Some(Kind::LabelDone)) {
                    return;
                }
                if self.row.is_none() {
                    if let Some(pos) = self.hrow {
                        let span = a
                            .colspan
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .and_then(|s| s.trim().parse::<i64>().ok())
                            .map_or(1, |n| n.clamp(1, 1 << 16));
                        let span = usize::try_from(span).unwrap_or(1);
                        self.hrow = Some(pos + span);
                        if cls.contains("context-header")
                            || cls.contains("taxonomy-dimensional-header-cell")
                        {
                            let dim = first_digits_after(cls, "col-index-").map(str::to_string);
                            self.set_capture(Kind::Header {
                                start: pos,
                                span,
                                dim,
                            });
                        }
                        return;
                    }
                }
                if cls.contains("financial-header-title") {
                    self.set_capture(Kind::MetaKey);
                } else if self.header_title.is_some() && self.row.is_none() {
                    let key = self.header_title.clone().unwrap_or_default();
                    self.set_capture(Kind::MetaVal(key));
                } else if self.row.is_some() && cls.contains("taxonomy-footnote-cell") {
                    self.set_capture(Kind::Footnote);
                } else if self.row.is_some() && cls.contains("taxonomy-context-value") {
                    let row = self.row.as_mut().unwrap();
                    let key = match first_digits_after(cls, "col-order-class-") {
                        Some(k) => k.to_string(),
                        None => row.values.len().to_string(),
                    };
                    row.values.push(ValB {
                        key,
                        raw: None,
                        text: String::new(),
                    });
                    self.set_capture(Kind::Value);
                }
            }
            Tag::Div => {
                if matches!(self.cap, Some(Kind::Value)) {
                    if let (Some(title), Some(row)) = (&a.title, self.row.as_mut()) {
                        if let Some(last) = row.values.last_mut() {
                            last.raw = title.as_deref().map(str::to_string);
                        }
                    }
                }
            }
            Tag::Br => {
                if self.cap.is_some() {
                    self.buf.push(' ');
                }
            }
            Tag::Raw | Tag::Other => {}
        }
    }

    fn end(&mut self, tag: Tag) {
        if matches!(self.cap, Some(Kind::LabelDone)) {
            if tag == Tag::Table {
                self.cap = None;
            }
            return;
        }
        if tag == Tag::Td && self.cap.is_some() {
            let kind = self.cap.take().unwrap();
            let text = collapse_ws(&self.buf);
            match kind {
                Kind::Header { start, span, dim } => {
                    if !text.is_empty() {
                        let role = self.role.unwrap_or(usize::MAX);
                        for position in start..start + span {
                            self.grid
                                .entry((role, position))
                                .or_default()
                                .push(text.clone());
                        }
                        if let Some(dim) = dim {
                            self.dims.entry(role).or_default().insert(dim, text);
                        }
                    }
                }
                Kind::MetaKey => self.header_title = Some(text),
                Kind::MetaVal(key) => {
                    match self.meta.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1 = text,
                        None => self.meta.push((key, text)),
                    }
                    self.header_title = None;
                }
                Kind::Footnote => {
                    if let Some(row) = self.row.as_mut() {
                        row.footnote = if text.is_empty() { None } else { Some(text) };
                    }
                }
                Kind::Value => {
                    if let Some(last) = self.row.as_mut().and_then(|r| r.values.last_mut()) {
                        last.text = text;
                    }
                }
                Kind::Label => {
                    if let Some(row) = self.row.as_mut() {
                        row.label = Some(text);
                    }
                    self.cap = Some(Kind::LabelDone);
                }
                Kind::LabelDone => unreachable!(),
            }
        } else if tag == Tag::Tr {
            if self.row.is_some() && self.cap.is_none() {
                let row = self.row.take().unwrap();
                if row.label.as_deref().is_some_and(|l| !l.is_empty()) {
                    self.rows.push(row);
                }
            }
            self.hrow = None;
        }
    }

    #[inline]
    fn data(&mut self, text: &str) {
        if matches!(self.cap, None | Some(Kind::LabelDone)) {
            return;
        }
        self.buf.push_str(&unescape(text));
    }

    fn feed(&mut self, html: &str) {
        let b = html.as_bytes();
        let n = b.len();
        let mut i = 0;
        while i < n {
            match memchr::memchr(b'<', &b[i..]) {
                None => {
                    self.data(&html[i..]);
                    break;
                }
                Some(off) => {
                    if off > 0 {
                        self.data(&html[i..i + off]);
                    }
                    i += off;
                }
            }
            let next = b.get(i + 1).copied();
            match next {
                Some(c) if c.is_ascii_alphabetic() => {
                    let name_start = i + 1;
                    let mut p = name_start;
                    while p < n && !is_ws(b[p]) && !matches!(b[p], b'/' | b'>' | 0) {
                        p += 1;
                    }
                    let tag = classify(&b[name_start..p]);
                    let want = matches!(tag, Tag::Table | Tag::Tr | Tag::Td | Tag::Div);
                    let mut attrs = Attrs::default();
                    let (end, self_closing) = scan_tag(html, p, want, &mut attrs);
                    i = end;
                    if tag != Tag::Other {
                        self.start(tag, &attrs);
                        if self_closing {
                            self.end(tag);
                        } else if tag == Tag::Raw {
                            let name = &html[name_start..p];
                            let close = find_raw_end(html, i, name);
                            self.data_raw(&html[i..close]);
                            i = close;
                        }
                    }
                }
                Some(b'/') => {
                    if b.get(i + 2).is_some_and(u8::is_ascii_alphabetic) {
                        let name_start = i + 2;
                        let mut p = name_start;
                        while p < n && !is_ws(b[p]) && !matches!(b[p], b'/' | b'>' | 0) {
                            p += 1;
                        }
                        let tag = classify(&b[name_start..p]);
                        i = match memchr::memchr(b'>', &b[p..]) {
                            Some(off) => p + off + 1,
                            None => n,
                        };
                        if matches!(tag, Tag::Table | Tag::Tr | Tag::Td) {
                            self.end(tag);
                        }
                    } else {
                        i = match memchr::memchr(b'>', &b[i..]) {
                            Some(off) => i + off + 1,
                            None => n,
                        };
                    }
                }
                Some(b'!') => {
                    if html[i..].starts_with("<!--") {
                        i = match html[i + 4..].find("-->") {
                            Some(off) => i + 4 + off + 3,
                            None => n,
                        };
                    } else {
                        i = match memchr::memchr(b'>', &b[i..]) {
                            Some(off) => i + off + 1,
                            None => n,
                        };
                    }
                }
                Some(b'?') => {
                    i = match memchr::memchr(b'>', &b[i..]) {
                        Some(off) => i + off + 1,
                        None => n,
                    };
                }
                Some(_) => {
                    self.data("<");
                    i += 1;
                }
                None => break,
            }
        }
    }

    /// Text of script/style elements is not entity-decoded.
    fn data_raw(&mut self, text: &str) {
        if !matches!(self.cap, None | Some(Kind::LabelDone)) {
            self.buf.push_str(text);
        }
    }

    fn column_label(&self, role: usize, key: &str) -> Option<String> {
        if let Some(dim) = self.dims.get(&role).and_then(|d| d.get(key)) {
            if !dim.is_empty() {
                return Some(dim.clone());
            }
        }
        let position = key.parse::<usize>().ok()?.checked_sub(1)?;
        let labels = self.grid.get(&(role, position))?;
        if labels.is_empty() {
            None
        } else {
            Some(labels.join(" / "))
        }
    }
}

/// Position of the `</name` that ends a raw-text element (or end of input).
fn find_raw_end(html: &str, from: usize, name: &str) -> usize {
    let b = html.as_bytes();
    let mut p = from;
    while let Some(off) = memchr::memchr(b'<', &b[p..]) {
        let at = p + off;
        if b.get(at + 1) == Some(&b'/')
            && b.len() >= at + 2 + name.len()
            && b[at + 2..at + 2 + name.len()].eq_ignore_ascii_case(name.as_bytes())
        {
            return at;
        }
        p = at + 1;
    }
    b.len()
}

fn collapse_opt(re: &Regex, content: &str) -> Option<String> {
    re.captures(content).map(|m| collapse_ws(&m[1]))
}

/// Parse one statement XLS given as UTF-8 text.
pub fn parse_statement_str(content: &str) -> ParsedStatement {
    let mut parser = Parser::default();
    parser.feed(content);

    let mut meta = StatementMeta {
        company_title: collapse_opt(&H1, content),
        disclosure_type: collapse_opt(&DISCLOSURE, content),
        ..Default::default()
    };
    meta.publish_time = kap_datetime(collapse_opt(&PUBLISH, content).as_deref());
    meta.year = collapse_opt(&YEAR, content).and_then(|s| s.parse().ok());
    meta.period = collapse_opt(&PERIOD, content).and_then(|s| s.parse().ok());
    for (name, value) in &parser.meta {
        if name.starts_with("Sunum Para Birimi") || name.starts_with("Presentation Currency") {
            let (currency, scale) = scale_of(value);
            meta.currency = currency;
            meta.scale = scale;
            meta.currency_text = Some(value.clone());
        } else if name.starts_with("Finansal Tablo Niteliği")
            || name.starts_with("Type of Financial Statement")
        {
            meta.consolidation = Some(value.clone());
        }
    }

    let mut kinds: HashMap<usize, &'static str> = HashMap::new();
    let mut labels: HashMap<(usize, String), Option<String>> = HashMap::new();
    let mut rows = Vec::with_capacity(parser.rows.len());
    for row in &parser.rows {
        let kind = *kinds
            .entry(row.role)
            .or_insert_with(|| statement_kind(Some(&parser.roles[row.role])));
        let mut values = Vec::with_capacity(row.values.len());
        for v in &row.values {
            let mut number = match v.raw.as_deref() {
                Some(raw) if !raw.is_empty() => tr_number(raw),
                _ => None,
            };
            if number.is_none() {
                number = tr_number(&v.text);
            }
            let column_label = match labels.get(&(row.role, v.key.clone())) {
                Some(l) => l.clone(),
                None => {
                    let l = parser.column_label(row.role, &v.key);
                    labels.insert((row.role, v.key.clone()), l.clone());
                    l
                }
            };
            values.push(StatementValue {
                column: v.key.clone(),
                column_label,
                value: number,
                text: if v.text.is_empty() {
                    None
                } else {
                    Some(v.text.clone())
                },
            });
        }
        rows.push(StatementRow {
            role: parser.roles[row.role].clone(),
            kind: kind.to_string(),
            order: row.order,
            label: row.label.clone().unwrap_or_default(),
            label_class: row.label_class.clone(),
            is_abstract: row.is_abstract,
            footnote: row.footnote.clone(),
            values,
        });
    }
    ParsedStatement { meta, rows }
}

/// Parse one statement XLS (HTML bytes, decoded as UTF-8 with replacement).
///
/// Returns the meta header facts and the data rows (role, kind, order, label, label class,
/// abstract flag, footnote and the value cells with column label, number and displayed text).
pub fn parse_statement(content: &[u8]) -> ParsedStatement {
    parse_statement_str(&String::from_utf8_lossy(content))
}
