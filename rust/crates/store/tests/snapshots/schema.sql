-- schema version 1
-- index attachments_disclosure
CREATE INDEX attachments_disclosure ON attachments(disclosure_index);
-- index companies_stock_code
CREATE INDEX companies_stock_code ON companies(stock_code);
-- index company_groups_code
CREATE INDEX company_groups_code ON company_groups(stock_code);
-- index disclosures_class
CREATE INDEX disclosures_class ON disclosures(disclosure_class, publish_time);
-- index disclosures_member
CREATE INDEX disclosures_member ON disclosures(mkk_member_oid, publish_time);
-- index disclosures_stock
CREATE INDEX disclosures_stock ON disclosures(stock_code, publish_time);
-- index disclosures_time
CREATE INDEX disclosures_time ON disclosures(publish_time);
-- index documents_type
CREATE INDEX documents_type ON documents(report_type);
-- index expected_filings_window
CREATE INDEX expected_filings_window ON expected_filings(start_date, end_date);
-- index funds_code
CREATE INDEX funds_code ON funds(code);
-- index item_values_member
CREATE INDEX item_values_member ON item_values(mkk_member_oid, item_id, year, period);
-- index memberships_member
CREATE INDEX memberships_member ON memberships(mkk_member_oid);
-- index statement_lines_label
CREATE INDEX statement_lines_label ON statement_lines(label);
-- index statement_lines_statement
CREATE INDEX statement_lines_statement ON statement_lines(statement_id, kind);
-- index statements_company
CREATE INDEX statements_company ON statements(stock_code, year, period);
-- index statements_member
CREATE INDEX statements_member ON statements(mkk_member_oid, year, period);
-- table attachments
CREATE TABLE attachments ( obj_id TEXT PRIMARY KEY, disclosure_index INTEGER, file_name TEXT, file_extension TEXT, local_path TEXT );
-- table ca_events
CREATE TABLE ca_events ( event_date TEXT NOT NULL, event_type TEXT NOT NULL, disclosure_index INTEGER NOT NULL, company_title TEXT, PRIMARY KEY (event_date, event_type, disclosure_index) );
-- table companies
CREATE TABLE companies ( mkk_member_oid TEXT PRIMARY KEY, kap_member_oid TEXT, title TEXT, stock_code TEXT, member_type TEXT, state TEXT, city TEXT, auditor TEXT, raw TEXT, updated_at TEXT, shares_traded INTEGER, kap_types TEXT, priority INTEGER );
-- table company_groups
CREATE TABLE company_groups ( scheme TEXT NOT NULL, group_name TEXT NOT NULL, position INTEGER, stock_code TEXT NOT NULL, title TEXT, PRIMARY KEY (scheme, group_name, stock_code) );
-- table data_sources
CREATE TABLE data_sources ( table_name TEXT PRIMARY KEY, provider TEXT, endpoint TEXT, page_url TEXT, row_link TEXT, notes TEXT );
-- table disclosure_bodies
CREATE TABLE disclosure_bodies ( disclosure_index INTEGER PRIMARY KEY, html TEXT, text TEXT );
-- table disclosure_search
CREATE VIRTUAL TABLE disclosure_search USING fts5( title, summary, text, tokenize='unicode61 remove_diacritics 2' );
-- table disclosures
CREATE TABLE disclosures ( disclosure_index INTEGER PRIMARY KEY, disclosure_id TEXT, publish_time TEXT, mkk_member_oid TEXT, stock_code TEXT, company_title TEXT, title TEXT, summary TEXT, disclosure_class TEXT, disclosure_type TEXT, disclosure_category TEXT, year INTEGER, period TEXT, fund_type TEXT, fund_oid TEXT, member_type TEXT, is_late INTEGER, is_blocked INTEGER, attachment_count INTEGER, related_disclosure_index INTEGER, raw TEXT, detail_loaded_at TEXT );
-- table documents
CREATE TABLE documents ( obj_id TEXT PRIMARY KEY, disclosure_index INTEGER, kind TEXT, pages INTEGER, has_text INTEGER, scanned INTEGER, needs_ocr INTEGER, report_type TEXT, text_method TEXT, text TEXT, fields TEXT, confidence TEXT, errors TEXT, analysed_at TEXT );
-- table etl_runs
CREATE TABLE etl_runs ( run_id INTEGER PRIMARY KEY AUTOINCREMENT, job TEXT, started_at TEXT, finished_at TEXT, status TEXT, rows INTEGER, requests INTEGER, message TEXT );
-- table etl_state
CREATE TABLE etl_state ( key TEXT PRIMARY KEY, value TEXT, updated_at TEXT );
-- table expected_filings
CREATE TABLE expected_filings ( scope TEXT NOT NULL, title TEXT NOT NULL, code TEXT, subject TEXT NOT NULL, rule_type TEXT NOT NULL, year TEXT, start_date TEXT NOT NULL, end_date TEXT, rule_oid TEXT, taxonomy_oid TEXT, raw TEXT, PRIMARY KEY (scope, title, subject, rule_type, start_date) );
-- table funds
CREATE TABLE funds ( fund_oid TEXT PRIMARY KEY, code TEXT, name TEXT, fund_type TEXT, fund_class TEXT, state TEXT, founder_oid TEXT, founder_title TEXT, raw TEXT, updated_at TEXT );
-- table item_values
CREATE TABLE item_values ( disclosure_index INTEGER NOT NULL, item_id TEXT NOT NULL, sector TEXT, mkk_member_oid TEXT, company_title TEXT, year INTEGER, period INTEGER, publish_time TEXT, consolidation TEXT, currency TEXT, scale INTEGER, layout TEXT, item_label TEXT, value REAL, PRIMARY KEY (disclosure_index, item_id) );
-- table memberships
CREATE TABLE memberships ( kap_member_oid TEXT PRIMARY KEY, mkk_member_oid TEXT, list_type TEXT, kap_member_type TEXT, kap_member_state TEXT, shares_traded INTEGER, kap_types TEXT, title TEXT, stock_code TEXT );
-- table sector_tree
CREATE TABLE sector_tree ( sector TEXT PRIMARY KEY, main_sector TEXT, position INTEGER );
-- table statement_cells
CREATE TABLE statement_cells ( line_id INTEGER NOT NULL, column_key TEXT NOT NULL, value REAL, raw_text TEXT, PRIMARY KEY (line_id, column_key) ) WITHOUT ROWID;
-- table statement_columns
CREATE TABLE statement_columns ( statement_id INTEGER NOT NULL, role TEXT NOT NULL, column_key TEXT NOT NULL, column_label TEXT, is_current INTEGER, PRIMARY KEY (statement_id, role, column_key) ) WITHOUT ROWID;
-- table statement_items
CREATE TABLE statement_items ( sector TEXT NOT NULL, item_id TEXT NOT NULL, label TEXT, PRIMARY KEY (sector, item_id) );
-- table statement_lines
CREATE TABLE statement_lines ( line_id INTEGER PRIMARY KEY, statement_id INTEGER NOT NULL, role TEXT, kind TEXT, row_order INTEGER, label TEXT, label_class TEXT, is_abstract INTEGER, footnote TEXT );
-- table statements
CREATE TABLE statements ( statement_id INTEGER PRIMARY KEY AUTOINCREMENT, disclosure_index INTEGER NOT NULL UNIQUE, stock_code TEXT, company_title TEXT, year INTEGER, period INTEGER, mkk_member_oid TEXT, publish_time TEXT, disclosure_type TEXT, consolidation TEXT, currency TEXT, scale INTEGER, source TEXT, loaded_at TEXT );
-- table subjects
CREATE TABLE subjects ( subject_oid TEXT NOT NULL, for_company INTEGER NOT NULL, disclosure_class TEXT, subject TEXT, PRIMARY KEY (subject_oid, for_company) );
-- view statement_values
CREATE VIEW statement_values AS SELECT l.statement_id, l.role, l.kind, l.row_order, l.label, l.label_class, l.is_abstract, l.footnote, c.column_key, k.column_label, k.is_current, c.value, c.raw_text FROM statement_cells c JOIN statement_lines l ON l.line_id = c.line_id LEFT JOIN statement_columns k ON k.statement_id = l.statement_id AND k.role = COALESCE(l.role, '') AND k.column_key = c.column_key;
-- view v_companies
CREATE VIEW v_companies AS SELECT c.mkk_member_oid, c.stock_code, c.title, c.member_type, c.state, c.city, c.auditor, c.kap_types, CASE WHEN c.state = 'A' AND c.member_type = 'IGS' AND c.shares_traded = 1 THEN 'traded' WHEN c.state = 'A' THEN 'not_traded' ELSE 'inactive' END AS listing, (SELECT group_concat(DISTINCT COALESCE(t.main_sector, t.sector)) FROM company_groups g JOIN sector_tree t ON t.sector = g.group_name WHERE g.scheme = 'sectors' AND instr(', ' || c.stock_code || ',', ', ' || g.stock_code || ',')) AS main_sectors, (SELECT group_concat(DISTINCT g.group_name) FROM company_groups g JOIN sector_tree t ON t.sector = g.group_name AND t.main_sector IS NOT NULL WHERE g.scheme = 'sectors' AND instr(', ' || c.stock_code || ',', ', ' || g.stock_code || ',')) AS sub_sectors FROM companies c;
-- view v_latest_statements
CREATE VIEW v_latest_statements AS SELECT s.* FROM statements s WHERE s.publish_time = (SELECT MAX(t.publish_time) FROM statements t WHERE COALESCE(t.mkk_member_oid, t.stock_code) = COALESCE(s.mkk_member_oid, s.stock_code) AND t.year = s.year AND t.period = s.period);
-- view v_statement_lines
CREATE VIEW v_statement_lines AS SELECT s.mkk_member_oid, s.stock_code, s.company_title, s.year, s.period, s.consolidation, s.currency, s.scale, s.disclosure_index, s.publish_time, v.kind, v.row_order, v.label, v.footnote, v.column_label, v.is_current, v.value FROM statement_values v JOIN statements s USING (statement_id);
