-- kapetl SQLite schema, shared by the Python package and the Rust binary.
-- Both run it on every open; keep statements idempotent (IF NOT EXISTS).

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

-- A statement is stored in three parts so that line facts and column headers are not
-- repeated in every cell (about 4x smaller and faster to load). The view
-- statement_values joins them back into one row per cell. These three tables carry no
-- FOREIGN KEY clauses on purpose: the checks made loading 13x slower. The store deletes a
-- statement's lines, columns and cells itself before it replaces the statement.
CREATE TABLE IF NOT EXISTS statement_lines (
    line_id INTEGER PRIMARY KEY,
    statement_id INTEGER NOT NULL,
    role TEXT,
    kind TEXT,
    row_order INTEGER,
    label TEXT,
    label_class TEXT,
    is_abstract INTEGER,
    footnote TEXT
);
CREATE INDEX IF NOT EXISTS statement_lines_statement ON statement_lines(statement_id, kind);
CREATE INDEX IF NOT EXISTS statement_lines_label ON statement_lines(label);

-- column headers per table (role): the same column number means different periods in
-- different tables of one statement
CREATE TABLE IF NOT EXISTS statement_columns (
    statement_id INTEGER NOT NULL,
    role TEXT NOT NULL,
    column_key TEXT NOT NULL,
    column_label TEXT,
    is_current INTEGER,
    PRIMARY KEY (statement_id, role, column_key)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS statement_cells (
    line_id INTEGER NOT NULL,
    column_key TEXT NOT NULL,
    value REAL,
    raw_text TEXT,
    PRIMARY KEY (line_id, column_key)
) WITHOUT ROWID;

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

-- one row per statement cell, with line facts and the column header
CREATE VIEW IF NOT EXISTS statement_values AS
SELECT l.statement_id, l.role, l.kind, l.row_order, l.label, l.label_class, l.is_abstract,
       l.footnote, c.column_key, k.column_label, k.is_current, c.value, c.raw_text
FROM statement_cells c
JOIN statement_lines l ON l.line_id = c.line_id
LEFT JOIN statement_columns k
       ON k.statement_id = l.statement_id AND k.role = COALESCE(l.role, '') AND k.column_key = c.column_key;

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

-- Where each table's data comes from. Rows carry their own KAP key
-- (disclosure_index -> https://www.kap.org.tr/tr/Bildirim/{n}); the source of
-- whole tables is recorded once here, and load times are in etl_runs.
CREATE TABLE IF NOT EXISTS data_sources (
    table_name TEXT PRIMARY KEY,
    provider TEXT,
    endpoint TEXT,
    page_url TEXT,
    row_link TEXT,
    notes TEXT
);
INSERT OR REPLACE INTO data_sources VALUES
 ('companies', 'KAP', 'GET /tr/api/company/items/{memberType}/{state}', 'https://www.kap.org.tr/tr/bist-sirketler', NULL, 'all member types, active and passive'),
 ('memberships', 'KAP', 'GET /tr/api/company/items/{memberType}/{state}', 'https://www.kap.org.tr/tr/bist-sirketler', NULL, 'one row per KAP membership'),
 ('funds', 'KAP', 'GET /tr/api/fund/criteria/{fundType}/{state}, /tr/api/fund/founder/{fundType}', 'https://www.kap.org.tr/tr/YatirimFonlari/ALL', NULL, NULL),
 ('company_groups', 'KAP', 'GET /tr/api/company/{indices|sectors|markets}/excel', 'https://www.kap.org.tr/tr/Endeksler', NULL, 'index, sector and market memberships'),
 ('sector_tree', 'KAP', 'GET /tr/Sektorler (sectorTitles in the page payload)', 'https://www.kap.org.tr/tr/Sektorler', NULL, NULL),
 ('subjects', 'KAP', 'GET /tr/api/disclosure/subjects/ALL/{Y|N}', NULL, NULL, NULL),
 ('statement_items', 'KAP', 'GET /tr/api/analysis/compare-items-by-sector/{sector}', NULL, NULL, 'XBRL item ids'),
 ('disclosures', 'KAP', 'POST /tr/api/disclosure/list/main', 'https://www.kap.org.tr/tr', 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', NULL),
 ('disclosure_bodies', 'KAP', 'GET /tr/api/notification/attachment-detail/{disclosureIndex}', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', 'HTML body and plain text'),
 ('attachments', 'KAP', 'GET /tr/api/notification/attachment-detail/{disclosureIndex}, /tr/api/file/download/{objId}', NULL, 'https://www.kap.org.tr/tr/api/file/download/{obj_id}', NULL),
 ('documents', 'kapetl', 'local analysis of downloaded attachments', NULL, 'https://www.kap.org.tr/tr/api/file/download/{obj_id}', 'derived'),
 ('statements', 'KAP', 'GET /tr/api/financialTable/download/{year}/{period}, /tr/api/home-financial/download-file/{mkkMemberOid}/{year}/{period}', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', 'statement XLS files parsed by kapetl'),
 ('statement_lines', 'KAP', 'see statements', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', 'one row per statement line'),
 ('statement_columns', 'KAP', 'see statements', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', 'column headers per table'),
 ('statement_cells', 'KAP', 'see statements', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', 'values; the view statement_values joins all three'),
 ('item_values', 'KAP', 'POST /tr/api/export/compareItems', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', NULL),
 ('expected_filings', 'KAP', 'POST /tr/api/expected-disclosure-inquiry/{company|fund}', NULL, NULL, 'filing windows'),
 ('ca_events', 'KAP', 'GET /tr/api/ca/allCa/{year}/{month}', NULL, 'https://www.kap.org.tr/tr/Bildirim/{disclosure_index}', NULL);
