"""Parsers for KAP files: statement XLS (HTML), compareItems XLSX, dates and numbers."""

import html
import io
import re
import xml.etree.ElementTree as ET
import zipfile
from datetime import datetime
from html.parser import HTMLParser

STATEMENT_ROLES = {
    "210": "balance_sheet",
    "310": "income_statement",
    "320": "income_statement",
    "410": "comprehensive_income",
    "420": "comprehensive_income",
    "510": "cash_flow",
    "520": "cash_flow",
    "610": "equity_changes",
}


def kap_datetime(text):
    """'24.02.2026 18:27:36' or '24-02-2026 18:27:36' or '24.02.2026' -> ISO string."""
    if not text:
        return None
    text = text.strip()
    for fmt in ("%d.%m.%Y %H:%M:%S", "%Y.%m.%d %H:%M:%S", "%d-%m-%Y %H:%M:%S", "%d.%m.%Y",
                "%d/%m/%Y %H:%M:%S", "%Y-%m-%d %H:%M:%S",
                "%Y-%m-%d", "%Y/%m/%d"):
        try:
            return datetime.strptime(text, fmt).isoformat(sep=" ")
        except ValueError:
            pass
    return text


def tr_number(text):
    """Parse Turkish formatted numbers: '29.086.476', '(1.234)', '-12,5'."""
    if text is None:
        return None
    text = str(text).strip().replace("\xa0", "").replace(" ", "")
    if not text or text in ("-", "--"):
        return None
    negative = text.startswith("(") and text.endswith(")")
    text = text.strip("()")
    if re.fullmatch(r"-?\d+(\.\d+)?", text) and text.count(".") == 1 and len(text.split(".")[1]) != 3:
        value = float(text)
    else:
        text = text.replace(".", "").replace(",", ".")
        try:
            value = float(text)
        except ValueError:
            return None
    return -value if negative else value


def scale_of(text):
    """'1.000 TL' -> ('TL', 1000); 'TL' -> ('TL', 1); '1000TL' -> ('TL', 1000)."""
    if not text:
        return None, None
    match = re.match(r"\s*([\d.,]*)\s*([A-Za-zÇĞİÖŞÜçğıöşü$€]+)", text)
    if not match:
        return text.strip(), None
    digits = match.group(1).replace(".", "").replace(",", "")
    return match.group(2), int(digits) if digits else 1


def _clean(parts):
    return " ".join(html.unescape("".join(parts)).split())


class _StatementParser(HTMLParser):
    """Collect header facts, column headers and data rows from a statement XLS.

    Column headers can span several value columns (e.g. a period over TP, YP
    and total). Header cells are laid on a position grid using colspan; value
    cell ``col-order-class-N`` sits at grid position N - 1. Dimensional tables
    (equity changes) also label columns with ``col-index-N``.
    """

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.meta = {}
        self.rows = []
        self.grid = {}          # (role, position) -> [labels]
        self.dims = {}          # (role, col-index) -> label
        self.role = None
        self.row = None         # current data row
        self.hrow = None        # current header row: {"pos": int}
        self.capture = None     # (kind, key, parts)
        self.header_title = None

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        cls = a.get("class") or ""
        if tag == "table":
            match = re.search(r"tbl_(\w+_role_\d+)", cls)
            if match:
                self.role = match.group(1)
            if self.row is not None and "taxonomy-title-panel" in cls and self.row["label"] is None:
                self.row["label_class"] = cls.replace("taxonomy-title-panel", "").strip()
                self.capture = ("label", None, [])
        elif tag == "tr":
            match = re.match(r"(\w+_role_\d+)-row-(\d+)", cls)
            if match:
                self.role = match.group(1)
                self.hrow = None
                self.row = {"role": self.role, "order": int(match.group(2)),
                            "abstract": "abstract-row" in cls, "label": None,
                            "label_class": None, "footnote": None, "values": []}
            elif self.row is None and self.role:
                self.hrow = {"pos": 0}
        elif tag == "td":
            if self.capture and self.capture[0] in ("label", "label_done"):
                return
            if self.hrow is not None and self.row is None:
                try:
                    span = max(int(a.get("colspan") or 1), 1)
                except ValueError:
                    span = 1
                start = self.hrow["pos"]
                self.hrow["pos"] += span
                if "context-header" in cls or "taxonomy-dimensional-header-cell" in cls:
                    match = re.search(r"col-index-(\d+)", cls)
                    self.capture = ("header", (start, span, match.group(1) if match else None), [])
                return
            if "financial-header-title" in cls:
                self.capture = ("metakey", None, [])
            elif self.header_title is not None and self.row is None:
                self.capture = ("metaval", self.header_title, [])
            elif self.row is not None and "taxonomy-footnote-cell" in cls:
                self.capture = ("footnote", None, [])
            elif self.row is not None and "taxonomy-context-value" in cls:
                match = re.search(r"col-order-class-(\d+)", cls)
                key = match.group(1) if match else str(len(self.row["values"]))
                self.row["values"].append({"key": key, "raw": None, "text": ""})
                self.capture = ("value", None, [])
        elif tag == "div":
            if self.capture and self.capture[0] == "value" and "title" in a:
                self.row["values"][-1]["raw"] = a["title"]
        elif tag == "br" and self.capture:
            self.capture[2].append(" ")

    def handle_endtag(self, tag):
        if self.capture and self.capture[0] == "label_done":
            if tag == "table":
                self.capture = None
            return
        if tag == "td" and self.capture:
            kind, key, parts = self.capture
            text = _clean(parts)
            self.capture = None
            if kind == "header":
                start, span, dim = key
                if text:
                    for position in range(start, start + span):
                        self.grid.setdefault((self.role, position), []).append(text)
                    if dim is not None:
                        self.dims[(self.role, dim)] = text
            elif kind == "metakey":
                self.header_title = text
            elif kind == "metaval":
                self.meta[key] = text
                self.header_title = None
            elif kind == "footnote":
                self.row["footnote"] = text or None
            elif kind == "value":
                self.row["values"][-1]["text"] = text
            elif kind == "label":
                self.row["label"] = text
                self.capture = ("label_done", None, [])
        elif tag == "tr":
            if self.row is not None and self.capture is None:
                if self.row["label"]:
                    self.rows.append(self.row)
                self.row = None
            self.hrow = None

    def handle_data(self, data):
        if self.capture and self.capture[0] != "label_done":
            self.capture[2].append(data)

    def column_label(self, role, key):
        dim = self.dims.get((role, key))
        if dim:
            return dim
        try:
            labels = self.grid.get((role, int(key) - 1))
        except ValueError:
            labels = None
        return " / ".join(labels) if labels else None


_META_PATTERNS = {
    "company_title": re.compile(r"<h1[^>]*>([^<]+)</h1>"),
    "publish_time": re.compile(r"(?:Gönderim Tarihi|Sending Date)\s*:\s*([0-9./: -]+)"),
    "disclosure_type": re.compile(r"(?:Bildirim Tipi|Disclosure Type)\s*:\s*(\w+)"),
    "year": re.compile(r"(?:Yıl|Year)\s*:\s*(\d{4})"),
    "period": re.compile(r"(?:Periyot|Period)\s*:\s*(\d)"),
}


def statement_kind(role):
    """Statement type from the role number: 210xxx balance sheet (2105xx off-balance
    sheet items of banks), 310/320 income, 410/420 comprehensive income, 510/520
    cash flow, 610 equity changes."""
    match = re.search(r"_role_(\d{6})", role or "") or re.search(r"_role_(\d{3})", role or "")
    if not match:
        return "other"
    code = match.group(1)
    if code.startswith("2105"):
        return "off_balance_sheet"
    return STATEMENT_ROLES.get(code[:3], "other")


def parse_statement(content):
    """Parse one statement XLS (bytes or str).

    Returns ``{"meta": {...}, "rows": [...]}``. Each row has role, kind,
    order, label, label_class, abstract, footnote and values; each value has
    column key, column label, number and the displayed text.
    """
    if isinstance(content, bytes):
        content = content.decode("utf-8", "replace")
    parser = _StatementParser()
    parser.feed(content)
    meta = {}
    for key, pattern in _META_PATTERNS.items():
        match = pattern.search(content)
        if match:
            meta[key] = " ".join(html.unescape(match.group(1)).split())
    meta["publish_time"] = kap_datetime(meta.get("publish_time"))
    for name, value in parser.meta.items():
        if name.startswith(("Sunum Para Birimi", "Presentation Currency")):
            meta["currency"], meta["scale"] = scale_of(value)
            meta["currency_text"] = value
        elif name.startswith(("Finansal Tablo Niteliği", "Type of Financial Statement")):
            meta["consolidation"] = value
    for key in ("year", "period"):
        if key in meta:
            meta[key] = int(meta[key])
    rows = []
    for row in parser.rows:
        values = []
        for value in row["values"]:
            number = tr_number(value["raw"]) if value["raw"] not in (None, "") else None
            if number is None:
                number = tr_number(value["text"])
            label = parser.column_label(row["role"], value["key"])
            values.append({"column": value["key"], "column_label": label,
                           "value": number, "text": value["text"] or None})
        rows.append({"role": row["role"], "kind": statement_kind(row["role"]),
                     "order": row["order"], "label": row["label"],
                     "label_class": row["label_class"], "abstract": row["abstract"],
                     "footnote": row["footnote"], "values": values})
    return {"meta": meta, "rows": rows}


ARCHIVE_NAME = re.compile(r"(?P<code>[^/_]+)_(?P<index>\d+)_(?P<year>\d{4})_(?P<period>\d)\.xls$")


def zip_name(info):
    """Decode a ZIP member name that KAP stores as UTF-8 without the flag."""
    if info.flag_bits & 0x800:
        return info.filename
    try:
        return info.filename.encode("cp437").decode("utf-8")
    except UnicodeError:
        return info.filename


def iter_statement_archive(path_or_file):
    """Yield (stock_code, disclosure_index, year, period, xls_bytes) from a KAP ZIP."""
    with zipfile.ZipFile(path_or_file) as archive:
        for info in archive.infolist():
            name = zip_name(info)
            match = ARCHIVE_NAME.search(name)
            if match:
                yield (match["code"], int(match["index"]), int(match["year"]),
                       int(match["period"]), archive.read(info))


_NS = {"m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}


def _safe_xml(data):
    """Parse XML that carries no DTD. Entity expansion and external entities
    both need a DOCTYPE, so rejecting it keeps the stdlib parser safe."""
    if b"<!DOCTYPE" in data[:4096].upper() or b"<!ENTITY" in data.upper():
        raise ValueError("XML with a DTD is not accepted.")
    return ET.fromstring(data)


def read_xlsx_rows(content):
    """Return the first sheet of an XLSX file as a list of string rows."""
    with zipfile.ZipFile(io.BytesIO(content)) as book:
        shared = []
        if "xl/sharedStrings.xml" in book.namelist():
            root = _safe_xml(book.read("xl/sharedStrings.xml"))
            for item in root.findall("m:si", _NS):
                shared.append("".join(t.text or "" for t in item.iter(f"{{{_NS['m']}}}t")))
        sheet = _safe_xml(book.read("xl/worksheets/sheet1.xml"))
    rows = []
    for row in sheet.iter(f"{{{_NS['m']}}}row"):
        cells = {}
        for cell in row.findall("m:c", _NS):
            ref = cell.get("r", "")
            column = 0
            for char in re.match(r"[A-Z]+", ref).group(0):
                column = column * 26 + ord(char) - 64
            kind = cell.get("t")
            value = cell.find("m:v", _NS)
            if kind == "s" and value is not None:
                text = shared[int(value.text)]
            elif kind == "inlineStr":
                text = "".join(t.text or "" for t in cell.iter(f"{{{_NS['m']}}}t"))
            else:
                text = value.text if value is not None else ""
            cells[column] = text
        if cells:
            rows.append([cells.get(i, "") for i in range(1, max(cells) + 1)])
    return rows


def parse_item_export(content, item_labels=None):
    """Parse a compareItems XLSX into records.

    Each record: company_title, disclosure_index, publish_time, year, period,
    consolidation, currency, scale, layout, item_label, value. ``item_labels``
    maps the column label back to item ids.
    """
    rows = read_xlsx_rows(content)
    header_at = next((i for i, row in enumerate(rows)
                      if len(row) > 2 and row[1] in ("Bildirim ID", "Disclosure ID")), None)
    if header_at is None:
        return []
    header = rows[header_at]
    fixed = 8
    records = []
    for row in rows[header_at + 1:]:
        if len(row) <= fixed or not row[1]:
            continue
        currency, scale = scale_of(row[6])
        for position in range(fixed, len(header)):
            label = header[position]
            text = row[position] if position < len(row) else ""
            records.append({
                "company_title": row[0], "disclosure_index": int(float(row[1])),
                "publish_time": kap_datetime(row[2]), "year": int(float(row[3])),
                "period": int(float(row[4])), "consolidation": row[5],
                "currency": currency, "scale": scale, "layout": row[7],
                "item_label": label,
                "item_id": (item_labels or {}).get(label),
                "value": tr_number(text), "text": text or None})
    return records


def parse_group_list(content):
    """Parse the indices/sectors/markets XLSX into (group, position, code, title).

    The sheet is a sequence of blocks: a group name row, a header row
    (Sıra, Kod, Unvan), then member rows, or 'Kayıt Bulunamadı' when empty.
    Sector blocks follow the KAP sector tree in order (main sector, then its
    sub-sectors) but the file does not mark the level.
    """
    rows = read_xlsx_rows(content)
    group = None
    members = []
    for row in rows[1:]:
        cells = [c.strip() for c in row]
        filled = [c for c in cells if c]
        if not filled:
            continue
        if len(filled) == 1 and len(cells[0]) and not cells[0].replace(".", "").isdigit():
            if cells[0] not in ("Kayıt Bulunamadı", "No Records Found"):
                group = cells[0]
            continue
        if cells[0] in ("Sıra", "No", "Order"):
            continue
        if group and len(cells) >= 3 and cells[1]:
            members.append((group, int(float(cells[0])) if cells[0] else None, cells[1], cells[2]))
    return members


def parse_sector_tree(text):
    """Main sectors and their sub-sectors from the /tr/Sektorler page.

    The page embeds ``"sectorTitles":[{"mainSector": ..., "normalSector": [...]}]``
    in its server-rendered payload, escaped inside a JS string. Returns
    (main_sector, sub_sector or None) pairs in page order.
    """
    import json
    marker = text.find("sectorTitles")
    start = text.find("[", marker) if marker >= 0 else -1
    if start < 0:
        return []
    depth, end = 0, None
    for position in range(start, len(text)):
        if text[position] == "[":
            depth += 1
        elif text[position] == "]":
            depth -= 1
            if depth == 0:
                end = position + 1
                break
    if end is None:
        return []
    chunk = text[start:end]
    if '\\"' in chunk:
        chunk = chunk.replace('\\\\', '\\').replace('\\"', '"')
    try:
        entries = json.loads(chunk)
    except ValueError:
        return []
    pairs = []
    for entry in entries:
        main = entry.get("mainSector") if isinstance(entry, dict) else None
        if not main:
            continue
        pairs.append((main, None))
        pairs.extend((main, sector) for sector in entry.get("normalSector") or [])
    return pairs


_SEARCH_COUNT = re.compile(r"için ([\d.]+) adet sonuç|([\d.,]+) results? (?:found|for)")
_SEARCH_LINK = re.compile(r'\\"href\\":\\"(/(?:tr|en)/[^"\\]+)\\"')


def parse_search_page(text):
    """Extract the result count and result links from a full-text search page."""
    count = None
    match = _SEARCH_COUNT.search(text)
    if match:
        count = int((match.group(1) or match.group(2)).replace(".", "").replace(",", ""))
    links = []
    for link in _SEARCH_LINK.findall(text):
        if ("/Bildirim/" in link or "/sirket-bilgileri/" in link or "/fon-bilgileri/" in link) \
                and link not in links:
            links.append(link)
    indexes = [int(m) for m in re.findall(r"/Bildirim/(\d+)", " ".join(links))]
    return {"count": count, "links": links, "disclosure_indexes": indexes}
