"""SQLite storage for KAP data.

Every loader is an upsert, so jobs can be re-run safely. Raw JSON is kept
next to the typed columns so that fields this schema does not name are still
available to queries (``json_extract(raw, '$.field')``).
"""

import json
import re
import sqlite3
from datetime import datetime, timezone

from .parse import kap_datetime

SCHEMA = """
CREATE TABLE IF NOT EXISTS companies (
    mkk_member_oid TEXT PRIMARY KEY,
    kap_member_oid TEXT,
    title TEXT,
    stock_code TEXT,
    member_type TEXT,
    state TEXT,
    city TEXT,
    auditor TEXT,
    raw TEXT,
    updated_at TEXT,
    shares_traded INTEGER,
    kap_types TEXT,
    priority INTEGER
);
CREATE INDEX IF NOT EXISTS companies_stock_code ON companies(stock_code);

-- one row per KAP membership; a company (mkk_member_oid) can have several,
-- e.g. a listed membership (IGS) and an older unlisted issuer one (IGMS)
CREATE TABLE IF NOT EXISTS memberships (
    kap_member_oid TEXT PRIMARY KEY,
    mkk_member_oid TEXT,
    list_type TEXT,
    kap_member_type TEXT,
    kap_member_state TEXT,
    shares_traded INTEGER,
    kap_types TEXT,
    title TEXT,
    stock_code TEXT
);
CREATE INDEX IF NOT EXISTS memberships_member ON memberships(mkk_member_oid);

CREATE TABLE IF NOT EXISTS sector_tree (
    sector TEXT PRIMARY KEY,
    main_sector TEXT,
    position INTEGER
);

CREATE TABLE IF NOT EXISTS funds (
    fund_oid TEXT PRIMARY KEY,
    code TEXT,
    name TEXT,
    fund_type TEXT,
    fund_class TEXT,
    state TEXT,
    founder_oid TEXT,
    founder_title TEXT,
    raw TEXT,
    updated_at TEXT
);
CREATE INDEX IF NOT EXISTS funds_code ON funds(code);

CREATE TABLE IF NOT EXISTS company_groups (
    scheme TEXT NOT NULL,
    group_name TEXT NOT NULL,
    position INTEGER,
    stock_code TEXT NOT NULL,
    title TEXT,
    PRIMARY KEY (scheme, group_name, stock_code)
);
CREATE INDEX IF NOT EXISTS company_groups_code ON company_groups(stock_code);

CREATE TABLE IF NOT EXISTS subjects (
    subject_oid TEXT NOT NULL,
    for_company INTEGER NOT NULL,
    disclosure_class TEXT,
    subject TEXT,
    PRIMARY KEY (subject_oid, for_company)
);

CREATE TABLE IF NOT EXISTS statement_items (
    sector TEXT NOT NULL,
    item_id TEXT NOT NULL,
    label TEXT,
    PRIMARY KEY (sector, item_id)
);

CREATE TABLE IF NOT EXISTS disclosures (
    disclosure_index INTEGER PRIMARY KEY,
    disclosure_id TEXT,
    publish_time TEXT,
    mkk_member_oid TEXT,
    stock_code TEXT,
    company_title TEXT,
    title TEXT,
    summary TEXT,
    disclosure_class TEXT,
    disclosure_type TEXT,
    disclosure_category TEXT,
    year INTEGER,
    period TEXT,
    fund_type TEXT,
    fund_oid TEXT,
    member_type TEXT,
    is_late INTEGER,
    is_blocked INTEGER,
    attachment_count INTEGER,
    related_disclosure_index INTEGER,
    raw TEXT,
    detail_loaded_at TEXT
);
CREATE INDEX IF NOT EXISTS disclosures_time ON disclosures(publish_time);
CREATE INDEX IF NOT EXISTS disclosures_member ON disclosures(mkk_member_oid, publish_time);
CREATE INDEX IF NOT EXISTS disclosures_stock ON disclosures(stock_code, publish_time);
CREATE INDEX IF NOT EXISTS disclosures_class ON disclosures(disclosure_class, publish_time);

CREATE TABLE IF NOT EXISTS disclosure_bodies (
    disclosure_index INTEGER PRIMARY KEY,
    html TEXT,
    text TEXT
);

CREATE TABLE IF NOT EXISTS attachments (
    obj_id TEXT PRIMARY KEY,
    disclosure_index INTEGER,
    file_name TEXT,
    file_extension TEXT,
    local_path TEXT
);
CREATE INDEX IF NOT EXISTS attachments_disclosure ON attachments(disclosure_index);

-- what the document layer found in a downloaded attachment
CREATE TABLE IF NOT EXISTS documents (
    obj_id TEXT PRIMARY KEY,
    disclosure_index INTEGER,
    kind TEXT,
    pages INTEGER,
    has_text INTEGER,
    scanned INTEGER,
    needs_ocr INTEGER,
    report_type TEXT,
    text_method TEXT,
    text TEXT,
    fields TEXT,
    confidence TEXT,
    errors TEXT,
    analysed_at TEXT
);
CREATE INDEX IF NOT EXISTS documents_type ON documents(report_type);

CREATE TABLE IF NOT EXISTS statements (
    statement_id INTEGER PRIMARY KEY AUTOINCREMENT,
    disclosure_index INTEGER NOT NULL UNIQUE,
    stock_code TEXT,
    company_title TEXT,
    year INTEGER,
    period INTEGER,
    mkk_member_oid TEXT,
    publish_time TEXT,
    disclosure_type TEXT,
    consolidation TEXT,
    currency TEXT,
    scale INTEGER,
    source TEXT,
    loaded_at TEXT
);
CREATE INDEX IF NOT EXISTS statements_company ON statements(stock_code, year, period);
CREATE INDEX IF NOT EXISTS statements_member ON statements(mkk_member_oid, year, period);

CREATE TABLE IF NOT EXISTS statement_values (
    statement_id INTEGER NOT NULL REFERENCES statements(statement_id) ON DELETE CASCADE,
    role TEXT,
    kind TEXT,
    row_order INTEGER,
    label TEXT,
    label_class TEXT,
    is_abstract INTEGER,
    footnote TEXT,
    column_key TEXT,
    column_label TEXT,
    is_current INTEGER,
    value REAL,
    raw_text TEXT
);
CREATE INDEX IF NOT EXISTS statement_values_statement ON statement_values(statement_id, kind);
CREATE INDEX IF NOT EXISTS statement_values_label ON statement_values(label);

CREATE TABLE IF NOT EXISTS item_values (
    disclosure_index INTEGER NOT NULL,
    item_id TEXT NOT NULL,
    sector TEXT,
    mkk_member_oid TEXT,
    company_title TEXT,
    year INTEGER,
    period INTEGER,
    publish_time TEXT,
    consolidation TEXT,
    currency TEXT,
    scale INTEGER,
    layout TEXT,
    item_label TEXT,
    value REAL,
    PRIMARY KEY (disclosure_index, item_id)
);
CREATE INDEX IF NOT EXISTS item_values_member ON item_values(mkk_member_oid, item_id, year, period);

CREATE TABLE IF NOT EXISTS expected_filings (
    scope TEXT NOT NULL,
    title TEXT NOT NULL,
    code TEXT,
    subject TEXT NOT NULL,
    rule_type TEXT NOT NULL,
    year TEXT,
    start_date TEXT NOT NULL,
    end_date TEXT,
    rule_oid TEXT,
    taxonomy_oid TEXT,
    raw TEXT,
    PRIMARY KEY (scope, title, subject, rule_type, start_date)
);
CREATE INDEX IF NOT EXISTS expected_filings_window ON expected_filings(start_date, end_date);

CREATE TABLE IF NOT EXISTS ca_events (
    event_date TEXT NOT NULL,
    event_type TEXT NOT NULL,
    disclosure_index INTEGER NOT NULL,
    company_title TEXT,
    PRIMARY KEY (event_date, event_type, disclosure_index)
);

CREATE TABLE IF NOT EXISTS etl_state (
    key TEXT PRIMARY KEY,
    value TEXT,
    updated_at TEXT
);

CREATE TABLE IF NOT EXISTS etl_runs (
    run_id INTEGER PRIMARY KEY AUTOINCREMENT,
    job TEXT,
    started_at TEXT,
    finished_at TEXT,
    status TEXT,
    rows INTEGER,
    requests INTEGER,
    message TEXT
);

CREATE VIEW IF NOT EXISTS v_statement_lines AS
SELECT s.mkk_member_oid, s.stock_code, s.company_title, s.year, s.period, s.consolidation, s.currency,
       s.scale, s.disclosure_index, s.publish_time, v.kind, v.row_order, v.label,
       v.footnote, v.column_label, v.is_current, v.value
FROM statement_values v JOIN statements s USING (statement_id);

CREATE VIEW IF NOT EXISTS v_companies AS
SELECT c.mkk_member_oid, c.stock_code, c.title, c.member_type, c.state, c.city, c.auditor,
       c.kap_types,
       CASE WHEN c.state = 'A' AND c.member_type = 'IGS' AND c.shares_traded = 1 THEN 'traded'
            WHEN c.state = 'A' THEN 'not_traded' ELSE 'inactive' END AS listing,
       (SELECT group_concat(DISTINCT COALESCE(t.main_sector, t.sector)) FROM company_groups g
          JOIN sector_tree t ON t.sector = g.group_name
         WHERE g.scheme = 'sectors'
           AND instr(', ' || c.stock_code || ',', ', ' || g.stock_code || ',')) AS main_sectors,
       (SELECT group_concat(DISTINCT g.group_name) FROM company_groups g
          JOIN sector_tree t ON t.sector = g.group_name AND t.main_sector IS NOT NULL
         WHERE g.scheme = 'sectors'
           AND instr(', ' || c.stock_code || ',', ', ' || g.stock_code || ',')) AS sub_sectors
FROM companies c;

CREATE VIEW IF NOT EXISTS v_latest_statements AS
SELECT s.* FROM statements s
WHERE s.publish_time = (SELECT MAX(t.publish_time) FROM statements t
                        WHERE COALESCE(t.mkk_member_oid, t.stock_code) = COALESCE(s.mkk_member_oid, s.stock_code)
                          AND t.year = s.year
                          AND t.period = s.period);
"""

FTS_SCHEMA = """
CREATE VIRTUAL TABLE IF NOT EXISTS disclosure_search USING fts5(
    title, summary, text, tokenize='unicode61 remove_diacritics 2'
);
"""

CA_TYPES = ("generalMeeting", "capitalIncreaseDecrease", "dividendPayment",
            "mergerDemergerAssignSubject", "retirementRight", "saleOutRight", "tenderOffer")


def now():
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat(sep=" ")


def _json(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def _bool(value):
    return None if value is None else int(bool(value))


def _int(value):
    try:
        return int(value)
    except (TypeError, ValueError):
        return None


def html_text(markup):
    """Plain text from an HTML fragment, for full-text search."""
    from html import unescape
    markup = re.sub(r"(?is)<(script|style)\b.*?</\1>", " ", markup or "")
    markup = re.sub(r"(?i)<br\s*/?>|</(p|div|tr|li|h\d)>", "\n", markup)
    text = unescape(re.sub(r"<[^>]+>", " ", markup))
    text = re.sub(r"[ \t\r\f\v]+", " ", text)
    return re.sub(r"\n\s*\n+", "\n", text).strip()


class Store:
    def __init__(self, path):
        self.path = path
        self.conn = sqlite3.connect(path)
        self.conn.row_factory = sqlite3.Row
        self.conn.execute("PRAGMA foreign_keys = ON")
        self.conn.execute("PRAGMA journal_mode = WAL")
        self._migrate()
        self.conn.executescript(SCHEMA)
        if self._relink:
            self.link_statements()
        try:
            self.conn.executescript(FTS_SCHEMA)
            self.has_fts = True
        except sqlite3.OperationalError:
            self.has_fts = False
        self.conn.commit()

    def _migrate(self):
        """Bring databases made by older versions up to the current schema."""
        columns = [r[1] for r in self.conn.execute("PRAGMA table_info(statements)")]
        company_columns = [r[1] for r in self.conn.execute("PRAGMA table_info(companies)")]
        for column in ("shares_traded INTEGER", "kap_types TEXT", "priority INTEGER"):
            if company_columns and column.split()[0] not in company_columns:
                self.conn.execute(f"ALTER TABLE companies ADD COLUMN {column}")
        self.conn.execute("DROP VIEW IF EXISTS v_companies")
        self._relink = bool(columns) and "mkk_member_oid" not in columns
        if self._relink:
            self.conn.execute("ALTER TABLE statements ADD COLUMN mkk_member_oid TEXT")
        # views are cheap: recreate them so that their definition follows the code
        self.conn.execute("DROP VIEW IF EXISTS v_statement_lines")
        self.conn.execute("DROP VIEW IF EXISTS v_latest_statements")
        self._code_map = None

    def member_for_code(self, code):
        """mkkMemberOid for a stock code as written in archives ('TAE-TRBNK')."""
        if self._code_map is None:
            self._code_map = {}
            for oid, codes, member_type in self.conn.execute(
                    "SELECT mkk_member_oid, stock_code, member_type FROM companies "
                    "ORDER BY member_type = 'IGS', state = 'A'"):
                for one in re.split(r"[,\s]+", codes or ""):
                    if one:
                        self._code_map[one.upper()] = oid
        for one in re.split(r"[-,\s]+", code or ""):
            if one.upper() in self._code_map:
                return self._code_map[one.upper()]
        return None

    def link_statements(self):
        """Fill statements.mkk_member_oid where it is missing."""
        self._code_map = None
        rows = self.conn.execute("SELECT statement_id, stock_code FROM statements "
                                 "WHERE mkk_member_oid IS NULL").fetchall()
        for statement_id, code in rows:
            oid = self.member_for_code(code)
            if oid:
                self.conn.execute("UPDATE statements SET mkk_member_oid = ? WHERE statement_id = ?",
                                  (oid, statement_id))
        return len(rows)

    def close(self):
        self.conn.close()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        if exc[0] is None:
            self.conn.commit()
        self.close()

    def commit(self):
        self.conn.commit()

    # State ----------------------------------------------------------------

    def get_state(self, key, default=None):
        row = self.conn.execute("SELECT value FROM etl_state WHERE key = ?", (key,)).fetchone()
        return row[0] if row else default

    def set_state(self, key, value):
        self.conn.execute(
            "INSERT INTO etl_state(key, value, updated_at) VALUES (?, ?, ?) "
            "ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            (key, str(value), now()))

    def start_run(self, job):
        cursor = self.conn.execute(
            "INSERT INTO etl_runs(job, started_at, status) VALUES (?, ?, 'running')", (job, now()))
        self.conn.commit()
        return cursor.lastrowid

    def finish_run(self, run_id, status, rows=0, requests=0, message=None):
        self.conn.execute(
            "UPDATE etl_runs SET finished_at = ?, status = ?, rows = ?, requests = ?, message = ? "
            "WHERE run_id = ?", (now(), status, rows, requests, message, run_id))
        self.conn.commit()

    # Reference data ---------------------------------------------------------

    def upsert_companies(self, rows, member_type, state):
        """Store one company/items list. The same company can appear in several
        lists (an active listed membership and old passive ones); the companies
        row keeps the most relevant one: active, then listed (IGS), then shares
        traded. Every membership is kept in ``memberships``."""
        stamp = now()
        data, members = [], []
        for r in rows:
            oid = r.get("mkkMemberOid")
            if not oid:
                continue
            kap_type = r.get("kapMemberType") or member_type
            kap_state = r.get("kapMemberState") or state
            traded = 1 if str(r.get("payIslemDurumu")) == "1" else 0
            priority = (kap_state == "A") * 4 + (kap_type == "IGS") * 2 + traded
            data.append((oid, r.get("kapMemberOid"), r.get("kapMemberTitle"), r.get("stockCode"),
                         kap_type, kap_state, r.get("cityName"), r.get("relatedMemberTitle"),
                         _json(r), stamp, traded, r.get("kapTypes"), priority))
            if r.get("kapMemberOid"):
                members.append((r["kapMemberOid"], oid, member_type, kap_type, kap_state, traded,
                                r.get("kapTypes"), r.get("kapMemberTitle"), r.get("stockCode")))
        self.conn.executemany(
            "INSERT INTO companies(mkk_member_oid, kap_member_oid, title, stock_code, member_type, "
            "state, city, auditor, raw, updated_at, shares_traded, kap_types, priority) "
            "VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(mkk_member_oid) DO UPDATE SET "
            "kap_member_oid=excluded.kap_member_oid, title=excluded.title, "
            "stock_code=COALESCE(excluded.stock_code, stock_code), "
            "member_type=excluded.member_type, state=excluded.state, city=excluded.city, "
            "auditor=excluded.auditor, raw=excluded.raw, updated_at=excluded.updated_at, "
            "shares_traded=excluded.shares_traded, kap_types=excluded.kap_types, "
            "priority=excluded.priority "
            "WHERE excluded.priority >= COALESCE(companies.priority, -1)", data)
        self.conn.executemany("INSERT OR REPLACE INTO memberships VALUES (?,?,?,?,?,?,?,?,?)",
                              members)
        return len(data)

    def replace_sector_tree(self, pairs):
        """pairs: (main_sector, sector or None) in page order."""
        if not pairs:
            return 0
        self.conn.execute("DELETE FROM sector_tree")
        rows = [(sector or main, main if sector else None, position)
                for position, (main, sector) in enumerate(pairs, 1)]
        self.conn.executemany("INSERT OR REPLACE INTO sector_tree VALUES (?,?,?)", rows)
        return len(rows)

    def upsert_funds(self, rows):
        stamp = now()
        data = [(r.get("fundOid"), r.get("fundCode"), r.get("fundName"), r.get("fundType"),
                 r.get("fundClass"), r.get("fundState"), r.get("mkkMemberOid"), r.get("title"),
                 _json(r), stamp)
                for r in rows if r.get("fundOid")]
        self.conn.executemany(
            "INSERT INTO funds VALUES (?,?,?,?,?,?,?,?,?,?) ON CONFLICT(fund_oid) DO UPDATE SET "
            "code=excluded.code, name=excluded.name, fund_type=excluded.fund_type, "
            "fund_class=excluded.fund_class, state=excluded.state, "
            "founder_oid=excluded.founder_oid, founder_title=excluded.founder_title, "
            "raw=excluded.raw, updated_at=excluded.updated_at", data)
        return len(data)

    def replace_groups(self, scheme, members):
        """Replace one scheme's (indices, sectors, markets) membership list."""
        self.conn.execute("DELETE FROM company_groups WHERE scheme = ?", (scheme,))
        self.conn.executemany("INSERT OR REPLACE INTO company_groups VALUES (?,?,?,?,?)",
                              [(scheme,) + tuple(m) for m in members])
        return len(members)

    def upsert_subjects(self, rows, for_company):
        data = [(r.get("subjectOid"), int(for_company), r.get("disclosureClass"), r.get("subject"))
                for r in rows if r.get("subjectOid")]
        self.conn.executemany("INSERT OR REPLACE INTO subjects VALUES (?,?,?,?)", data)
        return len(data)

    def upsert_statement_items(self, rows, sector):
        data = [(sector, r.get("itemId"), r.get("websiteLabel")) for r in rows if r.get("itemId")]
        self.conn.executemany("INSERT OR REPLACE INTO statement_items VALUES (?,?,?)", data)
        return len(data)

    # Disclosures ------------------------------------------------------------

    def upsert_disclosures(self, rows):
        data = []
        for row in rows:
            basic = row.get("disclosureBasic") or {}
            detail = row.get("disclosureDetail") or {}
            if not basic.get("disclosureIndex"):
                continue
            data.append((
                int(basic["disclosureIndex"]), basic.get("disclosureId"),
                kap_datetime(basic.get("publishDate")), basic.get("mkkMemberOid"),
                basic.get("stockCode"), basic.get("companyTitle"), basic.get("title"),
                basic.get("summary"), basic.get("disclosureClass"), basic.get("disclosureType"),
                basic.get("disclosureCategory"), _int(basic.get("year")),
                basic.get("donem") or basic.get("period"), basic.get("fundType"),
                detail.get("fundOid"), detail.get("memberType") or basic.get("senderType"),
                _bool(basic.get("isLate")), _bool(basic.get("isBlocked")),
                _int(basic.get("attachmentCount")), _int(detail.get("relatedDisclosureIndex")),
                _json(row)))
        self.conn.executemany(
            "INSERT INTO disclosures VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,NULL) "
            "ON CONFLICT(disclosure_index) DO UPDATE SET "
            "disclosure_id=excluded.disclosure_id, publish_time=excluded.publish_time, "
            "mkk_member_oid=COALESCE(excluded.mkk_member_oid, mkk_member_oid), "
            "stock_code=excluded.stock_code, company_title=excluded.company_title, "
            "title=excluded.title, summary=excluded.summary, "
            "disclosure_class=excluded.disclosure_class, disclosure_type=excluded.disclosure_type, "
            "disclosure_category=excluded.disclosure_category, year=excluded.year, "
            "period=excluded.period, fund_type=excluded.fund_type, "
            "fund_oid=COALESCE(excluded.fund_oid, fund_oid), "
            "member_type=COALESCE(excluded.member_type, member_type), "
            "is_late=excluded.is_late, is_blocked=excluded.is_blocked, "
            "attachment_count=excluded.attachment_count, "
            "related_disclosure_index=COALESCE(excluded.related_disclosure_index, related_disclosure_index), "
            "raw=excluded.raw", data)
        return len(data)

    def store_detail(self, detail):
        """Store one attachment-detail response: metadata, body and attachment list."""
        disclosure = detail.get("disclosure") or {}
        self.upsert_disclosures([disclosure])
        index = int(disclosure["disclosureBasic"]["disclosureIndex"])
        markup = "\n".join(part for part in (detail.get("disclosureBody") or []) if part)
        text = html_text(markup)
        self.conn.execute("INSERT OR REPLACE INTO disclosure_bodies VALUES (?,?,?)",
                          (index, markup, text))
        for item in detail.get("attachments") or []:
            self.conn.execute(
                "INSERT INTO attachments(obj_id, disclosure_index, file_name, file_extension) "
                "VALUES (?,?,?,?) ON CONFLICT(obj_id) DO UPDATE SET "
                "disclosure_index=excluded.disclosure_index, file_name=excluded.file_name, "
                "file_extension=excluded.file_extension",
                (item.get("objId"), index, item.get("fileName"), item.get("fileExtension")))
        if self.has_fts:
            basic = disclosure["disclosureBasic"]
            self.conn.execute("DELETE FROM disclosure_search WHERE rowid = ?", (index,))
            self.conn.execute("INSERT INTO disclosure_search(rowid, title, summary, text) "
                              "VALUES (?,?,?,?)",
                              (index, basic.get("title"), basic.get("summary"), text))
        self.conn.execute("UPDATE disclosures SET detail_loaded_at = ? WHERE disclosure_index = ?",
                          (now(), index))
        return index

    def store_document(self, obj_id, disclosure_index, result):
        self.conn.execute(
            "INSERT OR REPLACE INTO documents VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (obj_id, disclosure_index, result.get("kind"), result.get("pages"),
             _bool(result.get("has_text")), _bool(result.get("scanned")),
             _bool(result.get("needs_ocr")), result.get("report_type"),
             result.get("text_method"), result.get("text") or None,
             _json(result.get("fields") or {}), result.get("confidence"),
             _json(result.get("errors") or []), now()))
        if self.has_fts and result.get("text"):
            # make attachment text searchable next to the disclosure body
            row = self.conn.execute("SELECT title, summary FROM disclosures "
                                    "WHERE disclosure_index = ?", (disclosure_index,)).fetchone()
            body = self.conn.execute("SELECT text FROM disclosure_bodies "
                                     "WHERE disclosure_index = ?", (disclosure_index,)).fetchone()
            texts = [body[0] if body and body[0] else ""] + [t for (t,) in self.conn.execute(
                "SELECT text FROM documents WHERE disclosure_index = ? AND text IS NOT NULL",
                (disclosure_index,))]
            self.conn.execute("DELETE FROM disclosure_search WHERE rowid = ?", (disclosure_index,))
            self.conn.execute("INSERT INTO disclosure_search(rowid, title, summary, text) "
                              "VALUES (?,?,?,?)", (disclosure_index, row[0] if row else None,
                                                   row[1] if row else None, "\n".join(texts)))

    def set_attachment_path(self, obj_id, path):
        self.conn.execute("UPDATE attachments SET local_path = ? WHERE obj_id = ?", (path, obj_id))

    # Financial statements -----------------------------------------------------

    def has_statement(self, disclosure_index):
        return self.conn.execute("SELECT 1 FROM statements WHERE disclosure_index = ?",
                                 (disclosure_index,)).fetchone() is not None

    def store_statement(self, disclosure_index, stock_code, year, period, parsed, source,
                        member_oid=None):
        meta = parsed["meta"]
        member_oid = member_oid or self.member_for_code(stock_code)
        self.conn.execute("DELETE FROM statements WHERE disclosure_index = ?", (disclosure_index,))
        cursor = self.conn.execute(
            "INSERT INTO statements(disclosure_index, stock_code, company_title, year, period, "
            "mkk_member_oid, publish_time, disclosure_type, consolidation, currency, scale, "
            "source, loaded_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (disclosure_index, stock_code, meta.get("company_title"), meta.get("year") or year,
             meta.get("period") or period, member_oid, meta.get("publish_time"),
             meta.get("disclosure_type"),
             meta.get("consolidation"), meta.get("currency"), meta.get("scale"), source, now()))
        statement_id = cursor.lastrowid
        data = []
        for row in parsed["rows"]:
            for value in row["values"]:
                label = value["column_label"] or ""
                current = 1 if label.startswith(("Cari Dönem", "Current Period")) else (
                    0 if label.startswith(("Önceki Dönem", "Prior Period", "Previous Period")) else None)
                data.append((statement_id, row["role"], row["kind"], row["order"], row["label"],
                             row["label_class"], int(row["abstract"]), row["footnote"],
                             value["column"], value["column_label"], current, value["value"],
                             value["text"]))
        self.conn.executemany(
            "INSERT INTO statement_values VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)", data)
        return len(data)

    def upsert_item_values(self, records, sector, member_oids):
        """member_oids maps company title to mkkMemberOid."""
        data = [(r["disclosure_index"], r["item_id"] or r["item_label"], sector,
                 member_oids.get(r["company_title"]), r["company_title"], r["year"], r["period"],
                 r["publish_time"], r["consolidation"], r["currency"], r["scale"], r["layout"],
                 r["item_label"], r["value"])
                for r in records]
        self.conn.executemany(
            "INSERT OR REPLACE INTO item_values VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)", data)
        return len(data)

    # Calendars --------------------------------------------------------------

    def upsert_expected(self, rows, scope):
        """Company rows carry kapTitle/ruleTypeTerm; fund rows fundName/fundCode/ruleType."""
        data = [(scope, r.get("kapTitle") or r.get("fundName") or "",
                 r.get("stockCode") or r.get("fundCode"), r.get("subject") or "",
                 r.get("ruleTypeTerm") or r.get("ruleType") or "", str(r.get("year") or ""),
                 kap_datetime(r.get("startDate")) or "", kap_datetime(r.get("endDate")),
                 r.get("ruleOid"), r.get("taxonomyOid"), _json(r))
                for r in rows]
        self.conn.executemany(
            "INSERT OR REPLACE INTO expected_filings VALUES (?,?,?,?,?,?,?,?,?,?,?)", data)
        return len(data)

    def upsert_ca(self, days):
        data = []
        for day in days:
            event_date = (day.get("date") or "").replace("/", "-")
            for event_type in CA_TYPES:
                event = day.get(event_type)
                if not event:
                    continue
                titles = event.get("companies") or []
                for position, index in enumerate(event.get("disclosureIndex") or []):
                    title = titles[position] if position < len(titles) else None
                    data.append((event_date, event_type, int(index), title))
        self.conn.executemany("INSERT OR REPLACE INTO ca_events VALUES (?,?,?,?)", data)
        return len(data)

    # Queries ----------------------------------------------------------------

    def query(self, sql, params=()):
        cursor = self.conn.execute(sql, params)
        columns = [c[0] for c in cursor.description or []]
        return [dict(zip(columns, row)) for row in cursor.fetchall()]

    def counts(self):
        tables = ("companies", "memberships", "funds", "company_groups", "sector_tree",
                  "subjects", "statement_items", "disclosures",
                  "disclosure_bodies", "attachments", "statements", "statement_values",
                  "documents", "item_values", "expected_filings", "ca_events")
        return {t: self.conn.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0] for t in tables}
