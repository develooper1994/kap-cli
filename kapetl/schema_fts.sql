-- Optional full-text index (needs SQLite with FTS5).
CREATE VIRTUAL TABLE IF NOT EXISTS disclosure_search USING fts5(
    title, summary, text, tokenize='unicode61 remove_diacritics 2'
);
