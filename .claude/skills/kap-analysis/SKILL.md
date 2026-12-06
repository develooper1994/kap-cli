---
name: kap-analysis
description: Pull and analyse Turkish public company and fund data from KAP (kap.org.tr) with this repo's kapetl SQLite ETL. Use for BIST company financials, ratios, sector or index comparisons, disclosures, dividends and corporate actions, expected filings, fund disclosures, or any "Türkiye şirketleri temel analiz" question.
---

# KAP analysis with kapetl

`kapetl` (in this repo, Rust; also `pip install kapetl`) loads public KAP data
into one SQLite file with plain HTTPS, no browser and no key. Answer from the
database; fetch only what is missing. Run it as `kapetl ...` (binary or pip
script); from a checkout without either, use
`cargo run --release --manifest-path rust/Cargo.toml -p kapetl -- ...`.

## 1. Get the data

Give companies, funds, indices, sectors, periods and items by code or name;
never look up internal ids. Ambiguous names return a candidate list: pick one
and retry with its code.

```bash
export KAPETL_DB=kap.sqlite                     # or pass --db each time
kapetl status                         # what is loaded; start here
kapetl build --since 2020-01-01       # first time: offline database (resumable)
kapetl update                         # later: bring it up to date
kapetl statements --company "koç holding,THYAO" --year "son 3" --period yıllık
kapetl statements --index "BIST 30" --year 2026 --period "9 aylık"
kapetl items --sector imalat --year 2021-2025 --item "Toplam Varlıklar,Hasılat"
kapetl details --company ASELS --class "özel durum" --since 2026-11-01
kapetl check                          # if a job fails oddly: did KAP change?
```

Periods: `3 aylık`, `6 aylık`, `9 aylık`, `yıllık`, `tümü`. Years: `2025`,
`2021-2025`, `son 3`. Selections: `--company`, `--index`, `--sector`,
`--market`, `--listing "işlem gören" | "işlem görmeyen"`.

Ask before large downloads (each market archive is ~25 MB). Never run jobs
in parallel or lower `--interval`: KAP sits behind bot protection and answers
bursts with HTTP 429. If a command stops with a WAF/429 message, wait and run
the same command again; it resumes.

## 2. Query (offline)

```bash
kapetl find "türk hava"               # resolve names to codes
kapetl company aselsan                # groups, sectors, loaded periods
kapetl financials ASELS --period yıllık --table bilanço,gelir --format json
kapetl news "iş bankası" --days 30 --class "özel durum" --format json
kapetl calendar --days 14
kapetl search "temettü" --format json # FTS5 over loaded disclosure text
kapetl sql "SELECT ..." --format json  # read-only; json, jsonl, csv, table
kapetl schema
kapetl sources                                 # which KAP call fills each table
kapetl latest --format json                    # newest disclosures, live
```

From Python (code-act), rows come back as lists of dicts:

```python
import kapetl
db = kapetl.Database()                         # KAPETL_DB or the default path
db.financials("ASELS", year="2025", period="yıllık")   # {"heading", "rows"}
db.query("SELECT ...")                         # read-only SQL
```

`kapetl serve` exposes the same reads as JSON over HTTP (`/financials?name=`,
`/sql?q=`, ...) on 127.0.0.1:8765.

Key tables: `v_companies` (stock_code, title, `listing` = traded /
not_traded / inactive, main_sectors, sub_sectors), `memberships`,
`company_groups` (scheme indices/sectors/markets, group_name, stock_code),
`sector_tree` (sector, main_sector), `funds`, `disclosures`,
`disclosure_bodies`, `attachments`, `statements` with the normalized
`statement_lines` (one row per line: kind, row_order, label, footnote),
`statement_columns` (column_key, column_label, is_current) and
`statement_cells` (line_id, column_key, value); the view `statement_values`
joins them back into one wide row (views `v_statement_lines`,
`v_latest_statements` carry `mkk_member_oid` for joins with `v_companies`), `item_values`,
`expected_filings`, `ca_events`. Unnamed KAP fields are in each table's `raw`
JSON: `json_extract(raw,'$.paidCapital')`.

Attachments: `attachments` downloads, `documents` (offline) fills the
`documents` table: kind, report_type (activity_report, audit_report,
dividend, general_assembly, portfolio_distribution, prospectus, …), text,
needs_ocr, and extracted `fields` JSON (audit opinion, dividend per share,
meeting date, portfolio percentages). Check `needs_ocr` before trusting an
empty text; say so instead of guessing what a scanned document contains.

Non-traded companies that file statements (brokers, bond-only issuers) are
in the same tables; filter with `v_companies.listing`.

## 3. Rules that change the numbers

- **Scale.** `statements.scale` / `item_values.scale` is the unit multiplier (1, 1000, 1000000). Multiply before comparing companies.
- **Periods are cumulative.** period 1/2/3/4 = 3/6/9/12 months year to date. A quarter = this period minus the previous one; TTM = last annual + current YTD - prior-year same YTD. Some income statements also carry a "3 Aylık" column: filter `column_label NOT LIKE '%3 Aylık%'` for YTD.
- **Current vs prior.** `is_current = 1` is the reporting period, 0 the comparative column. Use the comparative only when the current year's statement is all you have.
- **Corrections.** A period can be filed more than once; use `v_latest_statements` (latest `publish_time`). Keep `disclosure_index` in results so the filing can be cited as `https://www.kap.org.tr/tr/Bildirim/{disclosure_index}`.
- **Consolidation.** `consolidation` is 'Konsolide' or 'Konsolide Olmayan'; do not mix them in one comparison.
- **Templates differ.** Banks, insurers, leasing/factoring and funds use other statement layouts (two-level columns such as "Cari Dönem … / TP", other labels, `off_balance_sheet`). Compare like with like: group by `company_groups` sector, or use `item_values` (XBRL ids are stable across companies of a sector template: GENERAL, FINANCE, INSURANCE).
- **Labels.** Common GENERAL-template labels: 'TOPLAM VARLIKLAR', 'TOPLAM DÖNEN VARLIKLAR', 'TOPLAM KISA VADELİ YÜKÜMLÜLÜKLER', 'TOPLAM YÜKÜMLÜLÜKLER', 'TOPLAM ÖZKAYNAKLAR', 'Hasılat', 'Satışların Maliyeti', 'BRÜT KAR (ZARAR)', 'DÖNEM KARI (ZARARI)'. A label can occur more than once in one statement; take the lowest `row_order` within the right `kind`.
- **Expected filings** give filing windows, not publication times. **CA calendar** is for current/future months; history is in the CA disclosures themselves.
- KAP is a disclosure platform: no market prices. Price-based ratios (P/E, P/B) need an outside price source; say so instead of guessing. Fund prices and fund data come from the sibling project [tefas-cli](https://github.com/develooper1994/tefas-cli); other asset price sources are listed in `NOTES-PRICES.md`.

## 4. Recipe: one ratio table for an index

```sql
WITH s AS (SELECT * FROM v_latest_statements WHERE year = 2026 AND period = 3),
v AS (
  SELECT statement_id, label, value,
         ROW_NUMBER() OVER (PARTITION BY statement_id, label ORDER BY row_order) AS n
  FROM statement_values
  WHERE is_current = 1 AND kind IN ('balance_sheet', 'income_statement')
    AND column_label NOT LIKE '%3 Aylık%'
    AND label IN ('TOPLAM DÖNEN VARLIKLAR', 'TOPLAM KISA VADELİ YÜKÜMLÜLÜKLER',
                  'TOPLAM ÖZKAYNAKLAR', 'TOPLAM VARLIKLAR', 'Hasılat', 'DÖNEM KARI (ZARARI)'))
SELECT s.stock_code, s.disclosure_index,
  MAX(CASE WHEN label = 'TOPLAM DÖNEN VARLIKLAR' THEN value END)
    / MAX(CASE WHEN label = 'TOPLAM KISA VADELİ YÜKÜMLÜLÜKLER' THEN value END) AS current_ratio,
  MAX(CASE WHEN label = 'DÖNEM KARI (ZARARI)' THEN value END)
    / MAX(CASE WHEN label = 'Hasılat' THEN value END) AS net_margin_ytd,
  MAX(CASE WHEN label = 'TOPLAM ÖZKAYNAKLAR' THEN value END)
    / MAX(CASE WHEN label = 'TOPLAM VARLIKLAR' THEN value END) AS equity_ratio
FROM s JOIN v USING (statement_id)
JOIN v_companies c USING (mkk_member_oid)
JOIN company_groups g ON instr(', ' || c.stock_code || ',', ', ' || g.stock_code || ',')
     AND g.scheme = 'indices' AND g.group_name = 'BIST 30'
WHERE v.n = 1
GROUP BY s.stock_code, s.disclosure_index;
```

Multi-code listings appear as 'TAE-TRBNK' in `statements.stock_code` and
'TAE, TRBNK' in `disclosures.stock_code`; `company_groups` holds single codes.

## 5. Reporting

State the period, consolidation, currency and scale for every figure, name
excluded companies (other template, missing filing), and cite the source
disclosure. Separate what the data shows from interpretation. This is
analysis, not investment advice.

More: `README.md` (ETL), `API.md` and `rust/crates/cli/api-reference.json` (every KAP call, limits).
