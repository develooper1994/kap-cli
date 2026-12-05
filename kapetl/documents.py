"""Deterministic, pre-AI handling of KAP attachments.

Identify a file, extract text when that is possible without a model, say when
OCR is needed, classify well-known report types and pull a few fields from
them. Standard library only: ``pypdf`` is used when importable, OCR binaries
(``tesseract``, ``pdftoppm``) only when found on PATH. Nothing here raises on
bad input; problems are reported in the ``errors`` list of :func:`analyse`.
"""

import datetime
import glob
import io
import os
import re
import shutil
import subprocess
import tempfile
import zipfile
import zlib
from html.parser import HTMLParser

from .names import fold
from .parse import _safe_xml, tr_number

try:  # optional
    import pypdf
except Exception:  # pragma: no cover - depends on the environment
    pypdf = None

MAX_STREAM = 20 * 1024 * 1024     # output cap for one decompressed stream
MAX_TOTAL = 200 * 1024 * 1024     # output cap for all streams of one file
MAX_OCR_PAGES = 20
MIN_CHARS_PER_PAGE = 80           # less text than this per page suggests OCR is needed
OCR_TIMEOUT = 180

# --------------------------------------------------------------------------
# Identification
# --------------------------------------------------------------------------

MIME = {
    "pdf": "application/pdf", "png": "image/png", "jpeg": "image/jpeg",
    "gif": "image/gif", "tiff": "image/tiff", "bmp": "image/bmp", "webp": "image/webp",
    "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "zip": "application/zip", "ole": "application/x-ole-storage",
    "html": "text/html", "text": "text/plain", "other": "application/octet-stream",
}
IMAGE_KINDS = ("png", "jpeg", "gif", "tiff", "bmp", "webp")
_EXTENSIONS = {".pdf": "pdf", ".png": "png", ".jpg": "jpeg", ".jpeg": "jpeg", ".gif": "gif",
               ".tif": "tiff", ".tiff": "tiff", ".bmp": "bmp", ".webp": "webp",
               ".xlsx": "xlsx", ".docx": "docx", ".pptx": "pptx", ".zip": "zip",
               ".xls": "ole", ".doc": "ole", ".ppt": "ole", ".htm": "html", ".html": "html",
               ".txt": "text", ".csv": "text", ".xml": "text"}
_MAGIC = [(b"\x89PNG\r\n\x1a\n", "png"), (b"\xff\xd8\xff", "jpeg"), (b"GIF87a", "gif"),
          (b"GIF89a", "gif"), (b"II*\x00", "tiff"), (b"MM\x00*", "tiff"),
          (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", "ole")]


def _result(kind):
    return {"kind": kind, "mime": MIME[kind]}


def _zip_kind(content):
    try:
        names = zipfile.ZipFile(io.BytesIO(content)).namelist()
    except Exception:
        return None
    for prefix, kind in (("xl/", "xlsx"), ("word/", "docx"), ("ppt/", "pptx")):
        if any(n.startswith(prefix) for n in names):
            return kind
    return "zip"


def sniff(content, file_name=None):
    """Identify a file: magic bytes first, then OOXML member names, then the extension."""
    content = content or b""
    head = content[:2048]
    ext = os.path.splitext(file_name or "")[1].lower()
    if b"%PDF-" in head[:1024]:
        return _result("pdf")
    for magic, kind in _MAGIC:
        if head.startswith(magic):
            return _result(kind)
    if head[:4] == b"RIFF" and head[8:12] == b"WEBP":
        return _result("webp")
    if head[:2] == b"BM" and len(head) >= 14 and head[6:10] == b"\x00\x00\x00\x00":
        return _result("bmp")
    if head[:2] in (b"PK",) and head[2:4] in (b"\x03\x04", b"\x05\x06"):
        kind = _zip_kind(content)
        if kind == "zip" and _EXTENSIONS.get(ext) in ("xlsx", "docx", "pptx"):
            kind = _EXTENSIONS[ext]
        return _result(kind or "zip")
    lowered = head.lstrip(b"\xef\xbb\xbf \t\r\n").lower()
    if lowered.startswith((b"<!doctype html", b"<html", b"<table")) or b"<html" in lowered[:1024]:
        return _result("html")
    if ext in _EXTENSIONS and not (ext in (".txt", ".csv", ".xml") and b"\x00" in head):
        return _result(_EXTENSIONS[ext])
    if head and b"\x00" not in head:
        try:
            head.decode("utf-8")
            return _result("text")
        except UnicodeDecodeError:
            if sum(b < 32 and b not in (9, 10, 13) for b in head) == 0:
                return _result("text")
    return _result("other")


# --------------------------------------------------------------------------
# PDF
# --------------------------------------------------------------------------

_OBJ = re.compile(rb"\d+\s+\d+\s+obj\b(.*?)(?:endobj|\Z)", re.S)
_STREAM = re.compile(rb"stream\r?\n")
_TEXT_OPS = re.compile(rb"[)>\]]\s*(?:Tj|TJ)(?![A-Za-z])|\)\s*['\"]")
_PAGE = re.compile(rb"/Type\s*/Page(?![A-Za-z])")
_FONT = re.compile(rb"/Type\s*/Font(?![A-Za-z])|/Font\s*<<|/Font\s+\d+\s+\d+\s+R")
_IMAGE = re.compile(rb"/Subtype\s*/Image(?![A-Za-z])")


def _inflate(data, cap):
    """Inflate with a hard output cap; keeps whatever was decoded before an error."""
    if cap <= 0:
        return b""
    decoder = zlib.decompressobj()
    try:
        return decoder.decompress(data, cap)
    except zlib.error:
        try:  # salvage a damaged stream byte-chunk by byte-chunk
            decoder, out = zlib.decompressobj(), b""
            for i in range(0, len(data), 512):
                out += decoder.decompress(data[i:i + 512], cap - len(out))
                if len(out) >= cap:
                    break
            return out
        except zlib.error:
            return out


def _objects(content):
    """Yield ``(head, stream)`` for each object: the dictionary text and the
    decoded stream (``None`` for images, unsupported filters and non-streams).
    Object streams are yielded as extra dictionary text."""
    total = 0
    for match in _OBJ.finditer(content):
        body = match.group(1)
        found = _STREAM.search(body)
        if not found:
            yield body, None
            continue
        head = body[:found.start()]
        raw = body[found.end():]
        end = raw.rfind(b"endstream")
        raw = raw[:end] if end >= 0 else raw
        data = None
        if _IMAGE.search(head) or b"/XRef" in head:
            pass
        elif b"/FlateDecode" in head:
            data = _inflate(raw, min(MAX_STREAM, MAX_TOTAL - total))
        elif b"/Filter" not in head:
            data = raw[:min(MAX_STREAM, max(MAX_TOTAL - total, 0))]
        total += len(data or b"")
        if data is not None and b"/ObjStm" in head:
            yield head + b"\n" + data, None
        else:
            yield head, data


def pdf_info(content):
    """Page count, encryption, text layer and image counts. Never raises."""
    info = {"pages": 0, "encrypted": False, "has_text": False, "images": 0, "scanned": False}
    try:
        content = content or b""
        info["encrypted"] = b"/Encrypt" in content
        count, fonts, text_ops = 0, False, False
        for head, stream in _objects(content):
            if b"/Pages" in head:
                count = max([count] + [int(n) for n in re.findall(rb"/Count\s+(\d+)", head)])
            info["pages"] += len(_PAGE.findall(head))
            info["images"] += len(_IMAGE.findall(head))
            fonts = fonts or bool(_FONT.search(head))
            if stream and not text_ops and b"BT" in stream:
                text_ops = bool(_TEXT_OPS.search(stream))
        info["pages"] = info["pages"] or count
        info["has_text"] = text_ops or fonts
        info["scanned"] = info["images"] > 0 and not info["has_text"]
    except Exception:  # pragma: no cover - defensive, parsing is tolerant already
        pass
    return info


def _ws(text):
    return "\n".join(line for line in (" ".join(l.split()) for l in text.splitlines()) if line)


_TOKEN = re.compile(rb"\s*(?:(\()|<(?!<)([0-9A-Fa-f\s]*)>|(\[)|(\])|([-+]?\d*\.?\d+)"
                    rb"|(/[^\s/()<>\[\]{}%]*)|([A-Za-z*'\"]+)|(<<|>>)|%[^\r\n]*)")
_ESCAPES = {ord("n"): 10, ord("r"): 13, ord("t"): 9, ord("b"): 8, ord("f"): 12}


def _literal(data, pos):
    """Read a PDF literal string starting after '('; returns (bytes, next position)."""
    out, depth, n = bytearray(), 1, len(data)
    while pos < n:
        c = data[pos]
        pos += 1
        if c == 0x5C and pos < n:  # backslash
            c = data[pos]
            pos += 1
            if 0x30 <= c <= 0x37:
                digits = bytes([c])
                while pos < n and len(digits) < 3 and 0x30 <= data[pos] <= 0x37:
                    digits += data[pos:pos + 1]
                    pos += 1
                out.append(int(digits, 8) & 0xFF)
            elif c in (10, 13):  # line continuation
                if c == 13 and pos < n and data[pos] == 10:
                    pos += 1
            else:
                out.append(_ESCAPES.get(c, c))
        elif c == 0x28:
            depth += 1
            out.append(c)
        elif c == 0x29:
            depth -= 1
            if depth == 0:
                break
            out.append(c)
        else:
            out.append(c)
    return bytes(out), pos


def _decode(raw):
    if raw[:2] == b"\xfe\xff":
        return raw[2:].decode("utf-16-be", "ignore")
    return raw.replace(b"\x00", b"").decode("cp1254", "ignore")


def _stream_text(data, budget):
    """Best-effort text of one content stream (string operands of Tj/TJ/'/")."""
    lines, line = [], []
    pending, array, nums = [], None, []
    last_y, pos, size, used = None, 0, len(data), 0

    def newline():
        if line:
            lines.append(" ".join(line))
            line.clear()

    while pos < size and used < budget:
        m = _TOKEN.match(data, pos)
        if not m:
            pos += 1
            continue
        pos = m.end()
        if m.group(1):  # literal string
            raw, pos = _literal(data, pos)
            (array if array is not None else pending).append(_decode(raw))
        elif m.group(2) is not None:  # hex string
            hexed = "".join(m.group(2).decode().split())
            hexed += "0" * (len(hexed) % 2)
            (array if array is not None else pending).append(_decode(bytes.fromhex(hexed)))
        elif m.group(3):
            array = []
        elif m.group(4):
            pending, array = array or [], None
        elif m.group(5):
            value = float(m.group(5))
            if array is not None:
                array.append(value)
            else:
                nums.append(value)
        elif m.group(7):
            op = m.group(7)
            if op in (b"Tj", b"'", b'"', b"TJ"):
                if op in (b"'", b'"'):
                    newline()
                piece = ""
                for item in pending:
                    piece += (" " if item < -250 else "") if isinstance(item, float) else item
                if piece.strip():
                    line.append(piece)
                    used += len(piece)
            elif op == b"Td" or op == b"TD":
                if len(nums) >= 2 and abs(nums[-1]) > 0.01:
                    newline()
            elif op == b"Tm":
                if len(nums) >= 6 and (last_y is None or abs(nums[5] - last_y) > 1):
                    newline()
                last_y = nums[5] if len(nums) >= 6 else last_y
            elif op in (b"T*", b"ET"):
                newline()
            elif op == b"ID":  # inline image: skip binary data
                pos = max(data.find(b"EI", pos), pos)
            pending, nums = [], []
    newline()
    return "\n".join(lines)


def pdf_text(content, use_pypdf=True):
    """Return ``(text, method)``; method is "pypdf", "stdlib" or "none"."""
    content = content or b""
    if use_pypdf and pypdf is not None:
        try:
            reader = pypdf.PdfReader(io.BytesIO(content))
            text = _ws("\n".join((page.extract_text() or "") for page in reader.pages))
            if text:
                return text, "pypdf"
        except Exception:
            pass
    parts, used = [], 0
    try:
        for _, stream in _objects(content):
            if stream and b"BT" in stream and _TEXT_OPS.search(stream):
                part = _stream_text(stream, 2_000_000 - used)
                used += len(part)
                parts.append(part)
                if used >= 2_000_000:
                    break
    except Exception:  # pragma: no cover - defensive
        pass
    text = _ws("\n".join(parts))
    return (text, "stdlib") if text else ("", "none")


# --------------------------------------------------------------------------
# OCR
# --------------------------------------------------------------------------

def _run(args, timeout=OCR_TIMEOUT):
    return subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          timeout=timeout, shell=False)


def _tesseract(path, lang):
    done = _run([shutil.which("tesseract"), path, "stdout", "-l", lang])
    if done.returncode != 0:
        raise RuntimeError(done.stderr.decode("utf-8", "replace").strip()[:200] or "tesseract failed")
    return done.stdout.decode("utf-8", "replace")


def ocr(content, kind, lang="tur"):
    """OCR an image or PDF. Returns ``(text, method)`` or ``(None, reason)``."""
    is_pdf = kind == "pdf"
    if not is_pdf and kind not in IMAGE_KINDS:
        return None, f"ocr not supported for {kind}"
    if not shutil.which("tesseract"):
        return None, "tesseract not installed"
    if is_pdf and not shutil.which("pdftoppm"):
        return None, "pdftoppm not installed"
    try:
        with tempfile.TemporaryDirectory() as tmp:
            source = os.path.join(tmp, "input." + ("pdf" if is_pdf else {"jpeg": "jpg"}.get(kind, kind)))
            with open(source, "wb") as handle:
                handle.write(content)
            if not is_pdf:
                return _ws(_tesseract(source, lang)), "tesseract"
            prefix = os.path.join(tmp, "page")
            done = _run([shutil.which("pdftoppm"), "-r", "200", "-png", "-f", "1",
                         "-l", str(MAX_OCR_PAGES), source, prefix])
            if done.returncode != 0:
                return None, "pdftoppm failed: " + done.stderr.decode("utf-8", "replace").strip()[:200]
            pages = sorted(glob.glob(prefix + "*.png"))
            if not pages:
                return None, "pdftoppm produced no pages"
            return _ws("\n".join(_tesseract(page, lang) for page in pages)), "pdftoppm+tesseract"
    except subprocess.TimeoutExpired:
        return None, "ocr timed out"
    except Exception as error:
        return None, f"ocr failed: {error}"


# --------------------------------------------------------------------------
# Classification
# --------------------------------------------------------------------------

def _type(key, label, *patterns):
    return {"key": key, "label": label, "patterns": [fold(p) for p in patterns]}


# Order matters: specific types first, generic ones last.
REPORT_TYPES = [
    _type("responsibility_statement", "Sorumluluk Beyanı", "Sorumluluk Beyanı"),
    _type("audit_report", "Bağımsız Denetim Raporu", "Bağımsız Denetim Raporu", "Denetçi Raporu"),
    _type("portfolio_distribution", "Portföy Dağılım Raporu", "Portföy Dağılım Raporu"),
    _type("weekly_report", "Haftalık Rapor", "Haftalık Rapor"),
    _type("dividend", "Kâr Payı Dağıtım", "Kar Payı Dağıtım", "Kâr Payı Dağıtım", "Kar Payı", "Temettü"),
    _type("capital_change", "Sermaye Değişikliği", "Sermaye Artırımı", "Sermaye Azaltımı",
          "Bedelsiz", "Bedelli"),
    _type("prospectus", "İzahname / İhraç Belgesi", "İzahname", "İhraç Belgesi"),
    _type("fund_info", "Fon Bilgi Formu", "Yatırımcı Bilgi Formu", "Fon Bilgi Formu", "İçtüzük"),
    _type("governance", "Kurumsal Yönetim", "Kurumsal Yönetim Uyum", "Kurumsal Yönetim Bilgi Formu"),
    _type("sustainability", "Sürdürülebilirlik", "Sürdürülebilirlik"),
    _type("rating", "Derecelendirme", "Derecelendirme"),
    _type("company_info_form", "Şirket Genel Bilgi Formu", "Şirket Genel Bilgi Formu"),
    _type("general_assembly", "Genel Kurul", "Genel Kurul", "Hazır Bulunanlar", "Toplantı Tutanağı",
          "Gündem"),
    _type("investor_presentation", "Yatırımcı Sunumu", "Yatırımcı Sunumu", "Sunum"),
    _type("material_event", "Özel Durum Açıklaması", "Özel Durum Açıklaması"),
    _type("activity_report", "Faaliyet Raporu", "Faaliyet Raporu"),
    _type("financial_report", "Finansal Rapor", "Finansal Rapor", "Finansal Tablo"),
]


def classify_report(title=None, subject=None, file_name=None):
    """Return the first matching REPORT_TYPES key for these labels, else "other"."""
    haystack = fold(" ".join(part for part in (title, subject, file_name) if part))
    for report in REPORT_TYPES:
        if any(pattern in haystack for pattern in report["patterns"]):
            return report["key"]
    return "other"


# --------------------------------------------------------------------------
# Field extractors
# --------------------------------------------------------------------------

_NUM = r"(\d[\d.]*(?:,\d+)?)"
_MONTHS = {"ocak": 1, "subat": 2, "mart": 3, "nisan": 4, "mayis": 5, "haziran": 6, "temmuz": 7,
           "agustos": 8, "eylul": 9, "ekim": 10, "kasim": 11, "aralik": 12}
_DATE_NUM = re.compile(r"(?<!\d)(\d{1,2})\s*[./-]\s*(\d{1,2})\s*[./-]\s*(\d{4})(?!\d)")
_DATE_TXT = re.compile(r"(?<!\d)(\d{1,2})\s+(" + "|".join(_MONTHS) + r")\s+(\d{4})(?!\d)")


def _low(text):
    return (text or "").replace("İ", "i").replace("I", "ı").lower()


def _number(token):
    return tr_number(token.rstrip(".,")) if token else None


def _iso_date(text):
    """Earliest dd.mm.yyyy or '15 Mart 2024' date in ``text`` as ISO, else None."""
    folded = fold(text)
    found = []
    for m in _DATE_NUM.finditer(_low(text)):
        found.append((m.start(), int(m.group(3)), int(m.group(2)), int(m.group(1))))
    for m in _DATE_TXT.finditer(folded):
        found.append((folded.find(m.group(0)), int(m.group(3)), _MONTHS[m.group(2)], int(m.group(1))))
    for _, year, month, day in sorted(found):
        try:
            return datetime.date(year, month, day).isoformat()
        except ValueError:
            continue
    return None


def _extract_audit(text):
    folded = " " + fold(text) + " "
    folded = folded.replace("unqualified", "unmodified")
    opinions = [("gorus_bildirmekten_kacinma", ("gorus bildirmekten kacinma", "disclaimer of opinion")),
                ("olumsuz", ("olumsuz gorus", "adverse opinion")),
                ("sartli", ("sartli gorus", "kosullu gorus", "qualified opinion")),
                ("olumlu", ("olumlu gorus", "unmodified opinion", "present fairly"))]
    opinion = next((key for key, words in opinions if any(w in folded for w in words)), None)
    fields = {"opinion": opinion,
              "going_concern_note": "isletmenin surekliligi" in folded or "going concern" in folded}
    return {"fields": fields, "confidence": "high" if opinion else "low"}


def _extract_dividend(text):
    low = _low(text)
    fields = {}
    for m in re.finditer(r"(br[uü]t|net)\b[^\d]{0,60}?" + _NUM, low):
        value = _number(m.group(2))
        if value is None:
            continue
        before = low[max(0, m.start() - 50):m.start()].rsplit("\n", 1)[-1]
        if "toplam" in before:
            name = "total_gross" if m.group(1) != "net" else "total_net"
        else:
            name = "gross_per_share" if m.group(1) != "net" else "net_per_share"
        fields.setdefault(name, value)
    m = re.search(r"(?:ödeme|dağıtım|odeme|dagitim)\s+tarihi[^\d]{0,30}(\d.{0,25})", low)
    if m and _iso_date(m.group(1)):
        fields["payment_date"] = _iso_date(m.group(1))
    if "gross_per_share" in fields and "net_per_share" in fields:
        confidence = "high"
    else:
        confidence = "medium" if fields else "low"
    return {"fields": fields, "confidence": confidence}


_PERCENT_LINE = re.compile(r"^(?P<item>.*?[^\W\d_].*?)\s+(?:%\s*(?P<a>\d[\d.,]*)|(?P<b>\d[\d.,]*)\s*%)$")


def _extract_portfolio(text):
    items = []
    for line in text.splitlines():
        m = _PERCENT_LINE.match(line.strip())
        if not m:
            continue
        percent = _number(m.group("a") or m.group("b"))
        if percent is not None and 0 <= percent <= 100:
            items.append({"item": m.group("item").strip(" :-"), "percent": percent})
    return {"fields": {"items": items},
            "confidence": "high" if len(items) >= 3 else "medium" if items else "low"}


def _extract_assembly(text):
    folded = fold(text)
    kind = ("olaganustu" if "olaganustu" in folded else "olagan" if "olagan" in folded else None)
    low = _low(text)
    m = re.search(r"(?:toplantı|toplanti)\s+tarihi\s*:?\s*(.{0,40})", low)
    date = (m and _iso_date(m.group(1))) or _iso_date(text)
    fields = {}
    if date:
        fields["meeting_date"] = date
    if kind:
        fields["meeting_type"] = kind
    return {"fields": fields, "confidence": "high" if len(fields) == 2 else "medium" if fields else "low"}


EXTRACTORS = {
    "audit_report": _extract_audit,
    "dividend": _extract_dividend,
    "portfolio_distribution": _extract_portfolio,
    "general_assembly": _extract_assembly,
}


# --------------------------------------------------------------------------
# Text from non-PDF formats
# --------------------------------------------------------------------------

def _decode_text(content):
    try:
        return content.decode("utf-8-sig")
    except UnicodeDecodeError:
        return content.decode("cp1254", "replace")


class _HtmlText(HTMLParser):
    _BREAK = {"tr", "p", "br", "div", "li", "table", "h1", "h2", "h3", "h4", "h5", "h6"}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts, self._skip = [], 0

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style"):
            self._skip += 1
        elif tag in self._BREAK:
            self.parts.append("\n")
        elif tag in ("td", "th"):
            self.parts.append("\t")

    def handle_endtag(self, tag):
        if tag in ("script", "style"):
            self._skip = max(0, self._skip - 1)
        elif tag in self._BREAK:
            self.parts.append("\n")

    def handle_data(self, data):
        if not self._skip:
            self.parts.append(data)


def _html_text(content):
    parser = _HtmlText()
    parser.feed(_decode_text(content))
    parser.close()
    return _ws("".join(parser.parts))


def _local(tag):
    return tag.rsplit("}", 1)[-1]


def _member(book, name):
    with book.open(name) as handle:
        return handle.read(MAX_STREAM)


def _xlsx_text(content):
    book = zipfile.ZipFile(io.BytesIO(content))
    names = book.namelist()
    shared = []
    if "xl/sharedStrings.xml" in names:
        root = _safe_xml(_member(book, "xl/sharedStrings.xml"))
        shared = ["".join(t.text or "" for t in si.iter() if _local(t.tag) == "t")
                  for si in root if _local(si.tag) == "si"]
    lines = []
    for name in sorted(n for n in names if re.fullmatch(r"xl/worksheets/sheet\d+\.xml", n)):
        for row in _safe_xml(_member(book, name)).iter():
            if _local(row.tag) != "row":
                continue
            cells = []
            for cell in row:
                value = "".join(v.text or "" for v in cell.iter() if _local(v.tag) in ("v", "t"))
                if cell.get("t") == "s" and value.isdigit() and int(value) < len(shared):
                    value = shared[int(value)]
                cells.append(value)
            lines.append("\t".join(cells))
    return _ws("\n".join(lines))


def _ooxml_text(content, prefix):
    """Paragraph text of docx (word/) or pptx (ppt/slides/) members."""
    book = zipfile.ZipFile(io.BytesIO(content))
    out = []
    for name in sorted(n for n in book.namelist() if n.startswith(prefix) and n.endswith(".xml")):
        for el in _safe_xml(_member(book, name)).iter():
            tag = _local(el.tag)
            if tag == "p":
                out.append("\n")
            elif tag == "t":
                out.append(el.text or "")
            elif tag in ("tab", "br"):
                out.append(" ")
    return _ws("".join(out))


# --------------------------------------------------------------------------
# Orchestration
# --------------------------------------------------------------------------

def analyse(content, file_name=None, title=None, subject=None, use_ocr=False, max_chars=200000):
    """Identify, extract text, classify and extract fields. Never raises."""
    kind_info = sniff(content, file_name)
    kind = kind_info["kind"]
    result = {"kind": kind, "mime": kind_info["mime"], "pages": None, "has_text": False,
              "scanned": False, "needs_ocr": False, "text": "", "text_method": "none",
              "report_type": "other", "fields": {}, "confidence": "low", "errors": []}
    text, method = "", "none"
    try:
        if kind == "pdf":
            info = pdf_info(content)
            result.update(pages=info["pages"], scanned=info["scanned"], has_text=info["has_text"])
            if info["encrypted"]:
                result["errors"].append("pdf is encrypted; text may be unreadable")
            text, method = pdf_text(content)
            # very little text for the page count: scanned pages or fonts without
            # a usable encoding; OCR is the way to read it
            sparse = info["images"] > 0 and                 len(text.strip()) < MIN_CHARS_PER_PAGE * max(info["pages"] or 1, 1)
            result["needs_ocr"] = (not text and (info["scanned"] or info["images"] > 0
                                                 or not info["has_text"])) or bool(text and sparse)
            if text and sparse:
                result["errors"].append("little text next to page images; the content is "
                                        "probably an image (OCR needed)")
        elif kind in IMAGE_KINDS:
            result["needs_ocr"] = True
        elif kind == "xlsx":
            text, method = _xlsx_text(content), "xlsx"
        elif kind == "docx":
            text, method = _ooxml_text(content, "word/"), "docx"
        elif kind == "pptx":
            text, method = _ooxml_text(content, "ppt/slides/"), "pptx"
        elif kind == "html":
            text, method = _html_text(content), "html"
        elif kind == "text":
            text, method = _ws(_decode_text(content)), "text"
        elif kind == "ole":
            result["errors"].append("old Office binary format: no text extraction")
        elif kind == "zip":
            result["errors"].append("zip archive: extract members and analyse them separately")
    except Exception as error:
        result["errors"].append(f"text extraction failed: {error}")
    if result["needs_ocr"] and use_ocr:
        ocr_text, ocr_method = ocr(content, kind)
        if ocr_text is None:
            result["errors"].append(ocr_method)
        elif ocr_text:
            text, method, result["needs_ocr"] = ocr_text, ocr_method, False
    result["has_text"] = result["has_text"] or bool(text)
    result["text"], result["text_method"] = text[:max_chars], (method if text else "none")
    result["report_type"] = classify_report(title, subject, file_name)
    extractor = EXTRACTORS.get(result["report_type"])
    if extractor and text:
        try:
            found = extractor(text)
            result["fields"], result["confidence"] = found["fields"], found["confidence"]
        except Exception as error:
            result["errors"].append(f"field extraction failed: {error}")
    return result
