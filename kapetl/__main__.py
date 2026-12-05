"""Command line: ``python -m kapetl [--db kap.sqlite] <command>``.

Companies, funds, indices, sectors, periods and statement items are given by
code or name (``ASELS``, ``aselsan``, ``"BIST 30"``, ``yıllık``,
``"Toplam Varlıklar"``); internal KAP ids are never required.
"""

import argparse
import csv
import json
import os
import sys
from datetime import date, timedelta

from . import __version__, api, names
from .client import KapClient, KapError
from .db import Store
from .pipeline import Pipeline

KINDS = {
    "bilanco": "balance_sheet", "balance": "balance_sheet", "gelir": "income_statement",
    "income": "income_statement", "kapsamli": "comprehensive_income",
    "nakit": "cash_flow", "cash": "cash_flow", "ozkaynak": "equity_changes",
    "equity": "equity_changes", "nazim": "off_balance_sheet",
}
KIND_LABELS = {
    "balance_sheet": "Bilanço", "income_statement": "Gelir tablosu",
    "comprehensive_income": "Kapsamlı gelir", "cash_flow": "Nakit akış",
    "equity_changes": "Özkaynak değişim", "off_balance_sheet": "Nazım hesaplar",
    "other": "Diğer",
}


def _list(text):
    return [part.strip() for part in (text or "").split(",") if part.strip()]


def _print_rows(rows, fmt):
    if fmt == "json":
        json.dump(rows, sys.stdout, ensure_ascii=False, indent=1, default=str)
        sys.stdout.write("\n")
    elif fmt == "jsonl":
        for row in rows:
            sys.stdout.write(json.dumps(row, ensure_ascii=False, default=str) + "\n")
    elif fmt == "csv":
        if rows:
            writer = csv.DictWriter(sys.stdout, fieldnames=list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)
    else:
        if not rows:
            print("(no rows)")
            return
        columns = list(rows[0])
        cells = [[_cell(r[c]) for c in columns] for r in rows]
        widths = [max(len(c), *(len(row[i]) for row in cells)) for i, c in enumerate(columns)]
        print("  ".join(c.ljust(w) for c, w in zip(columns, widths)))
        for row in cells:
            print("  ".join(v.rjust(w) if _numeric(v) else v.ljust(w)
                            for v, w in zip(row, widths)))


def _cell(value):
    if value is None:
        return ""
    if isinstance(value, float):
        return f"{value:,.0f}".replace(",", ".") if abs(value) >= 1000 or value == int(value) \
            else f"{value:.4g}".replace(".", ",")
    return " ".join(str(value).split())[:70]


def _numeric(text):
    return bool(text) and text.replace(".", "").replace(",", "").lstrip("-").isdigit()


def _format_arg(parser, default="table"):
    parser.add_argument("--format", choices=("table", "json", "jsonl", "csv"), default=default)


def _selection_args(parser, help_suffix=""):
    parser.add_argument("--company", "--stock", dest="company",
                        help="stock codes or names, comma separated " + help_suffix)
    parser.add_argument("--index", help='index name, e.g. "BIST 30"')
    parser.add_argument("--sector", help='sector name, e.g. "İmalat"')
    parser.add_argument("--market", help='market name, e.g. "Yıldız Pazar"')
    parser.add_argument("--listing", help="işlem gören (traded) or işlem görmeyen (not traded)")


def build_parser():
    parser = argparse.ArgumentParser(
        prog="python -m kapetl",
        description="Browserless ETL for public KAP data into an offline SQLite database.")
    parser.add_argument("--db", default=os.environ.get("KAPETL_DB", "kap.sqlite"),
                        help="SQLite file (default: $KAPETL_DB or kap.sqlite)")
    parser.add_argument("--lang", choices=("tr", "en"), default="tr")
    parser.add_argument("--interval", type=float, default=0.5,
                        help="minimum seconds between requests (default 0.5)")
    parser.add_argument("--quiet", action="store_true", help="no progress on stderr")
    parser.add_argument("--version", action="version", version=__version__)
    sub = parser.add_subparsers(dest="command", required=True, metavar="command")

    # --- offline database -------------------------------------------------------
    p = sub.add_parser("build", help="create or extend the offline database (resumable)")
    p.add_argument("--since", default=str(date.today().year - 2) + "-01-01",
                   help="first disclosure date, YYYY-MM-DD (default: two years back)")
    p.add_argument("--years", help="statement years: 2020-2026 or 'son 3' (default: from --since)")
    p.add_argument("--periods", default="tümü", help="3 aylık, 6 aylık, 9 aylık, yıllık or tümü")
    p.add_argument("--details", type=int, default=0, metavar="N",
                   help="also load the text of the newest N disclosures")
    p.add_argument("--no-funds", action="store_true")
    p.add_argument("--force", action="store_true", help="reload finished parts")
    p.add_argument("--keep", help="folder to keep the downloaded market archives")

    p = sub.add_parser("update", help="bring the database up to date (daily run)")
    p.add_argument("--details", type=int, default=500, metavar="N")
    p.add_argument("--statements", type=int, default=50, metavar="N",
                   help="most companies to fetch new statements for")
    p.add_argument("--no-funds", action="store_true")
    sub.add_parser("run", help="same as update").set_defaults(
        details=500, statements=50, no_funds=False)

    sub.add_parser("init", help="create an empty database")
    sub.add_parser("status", help="what is loaded, watermarks and recent runs")
    sub.add_parser("schema", help="print the database schema")

    # --- single jobs --------------------------------------------------------------
    sub.add_parser("reference", help="companies, funds, indices, sectors, markets, subjects")

    p = sub.add_parser("disclosures", help="disclosure list (continues from the watermark)")
    p.add_argument("--since", help="YYYY-MM-DD")
    p.add_argument("--until", help="YYYY-MM-DD")
    p.add_argument("--days", type=int, default=30, help="first run: how many days back")
    p.add_argument("--no-funds", action="store_true")

    p = sub.add_parser("details", help="disclosure text and attachment lists")
    _selection_args(p)
    p.add_argument("--limit", type=int, default=200, help="0 for no limit")
    p.add_argument("--class", dest="disclosure_class",
                   help="finansal rapor, özel durum, düzenleyici kurum, diğer, hak kullanımı")
    p.add_argument("--since", help="YYYY-MM-DD")

    p = sub.add_parser("attachments", help="download attachment files")
    p.add_argument("--dir", default="kap_files")
    p.add_argument("--ext", help="e.g. pdf,xlsx")
    p.add_argument("--limit", type=int, default=100, help="0 for no limit")
    p.add_argument("--since", help="YYYY-MM-DD")
    p.add_argument("--class", dest="disclosure_class")

    p = sub.add_parser("documents", help="analyse downloaded attachments (offline)")
    p.add_argument("--limit", type=int, default=100, help="0 for no limit")
    p.add_argument("--ocr", action="store_true",
                   help="OCR scanned PDFs and images (needs tesseract and pdftoppm)")
    p.add_argument("--force", action="store_true")

    p = sub.add_parser("statements", help="full financial statements")
    _selection_args(p, "(default: the whole market archive)")
    p.add_argument("--year", help="2025, 2023-2025 or 'son 3'")
    p.add_argument("--period", default="tümü", help="3 aylık, 6 aylık, 9 aylık, yıllık, tümü")
    p.add_argument("--new", action="store_true", help="only filings without stored statements")
    p.add_argument("--limit", type=int, default=50, help="with --new")
    p.add_argument("--force", action="store_true")
    p.add_argument("--keep", help="folder to keep the downloaded market archives")

    p = sub.add_parser("items", help="chosen statement items for many companies")
    _selection_args(p, "(default: all active listed companies)")
    p.add_argument("--year", required=True, help="2025, 2021-2025 or 'son 5'")
    p.add_argument("--period", default="yıllık")
    p.add_argument("--item", help='item names or ids, e.g. "Toplam Varlıklar,Hasılat"')
    p.add_argument("--template", choices=api.STATEMENT_SECTORS, default="GENERAL",
                   help="statement template: GENERAL, FINANCE or INSURANCE")
    p.add_argument("--batch", type=int, default=25)

    p = sub.add_parser("expected", help="load expected filings")
    p.add_argument("--since")
    p.add_argument("--until")
    p.add_argument("--no-funds", action="store_true")

    p = sub.add_parser("ca", help="load the corporate action calendar")
    p.add_argument("--year", type=int)
    p.add_argument("--month", help="12 or 1-12")

    # --- reading (offline) ---------------------------------------------------------
    p = sub.add_parser("find", help="find companies, funds, indices, sectors or items by name")
    p.add_argument("text")
    p.add_argument("--limit", type=int, default=20)
    _format_arg(p)

    p = sub.add_parser("company", help="summary of one company")
    p.add_argument("name", help="stock code or name")
    _format_arg(p, "json")

    p = sub.add_parser("financials", help="a company's statement lines")
    p.add_argument("name", help="stock code or name")
    p.add_argument("--year", help="default: latest loaded")
    p.add_argument("--period", help="3 aylık, 6 aylık, 9 aylık or yıllık (default: latest)")
    p.add_argument("--table", default="bilanço,gelir",
                   help="bilanço, gelir, kapsamlı, nakit, özkaynak, nazım or tümü")
    p.add_argument("--all-rows", action="store_true", help="include empty rows")
    _format_arg(p)

    p = sub.add_parser("news", help="latest disclosures, optionally for a company")
    p.add_argument("name", nargs="?", help="stock code or name")
    p.add_argument("--days", type=int, default=7)
    p.add_argument("--class", dest="disclosure_class")
    p.add_argument("--limit", type=int, default=50)
    _format_arg(p)

    p = sub.add_parser("calendar", help="expected filings and corporate actions ahead")
    p.add_argument("name", nargs="?", help="stock code or name")
    p.add_argument("--days", type=int, default=30)
    _format_arg(p)

    p = sub.add_parser("check", help="verify that the KAP calls still work (site changes)")
    p.add_argument("--bundle", action="store_true",
                   help="also compare API paths in the site's scripts with api-reference.json")
    _format_arg(p)

    p = sub.add_parser("sql", help="read-only SQL query")
    p.add_argument("query")
    _format_arg(p, "json")

    p = sub.add_parser("search", help="full-text search in loaded disclosure text")
    p.add_argument("text")
    p.add_argument("--limit", type=int, default=20)
    _format_arg(p)
    return parser


OFFLINE = {"documents", "sql", "find", "company", "financials", "news", "calendar", "search", "status",
           "schema", "init"}


def main(argv=None):
    args = build_parser().parse_args(argv)
    log = (lambda message: None) if args.quiet else None
    try:
        if args.command == "sql":
            return _sql(args)
        with Store(args.db) as store:
            client = None if args.command in OFFLINE else \
                KapClient(lang=args.lang, min_interval=args.interval)
            pipeline = Pipeline(store, client, **({"log": log} if log else {}))
            return _dispatch(args, store, pipeline) or 0
    except KapError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("interrupted; run the same command again to continue", file=sys.stderr)
        return 130
    except BrokenPipeError:  # output piped into head or similar
        sys.stdout = open(os.devnull, "w")
        return 0


def _sql(args):
    import sqlite3
    if not os.path.exists(args.db):
        raise KapError(f"{args.db} does not exist.")
    uri = "file:" + os.path.abspath(args.db).replace("\\", "/") + "?mode=ro"
    conn = sqlite3.connect(uri, uri=True)
    try:
        cursor = conn.execute(args.query)
        columns = [c[0] for c in cursor.description or []]
        _print_rows([dict(zip(columns, row)) for row in cursor.fetchall()], args.format)
    except sqlite3.Error as error:
        raise KapError(f"SQL error: {error}") from error
    finally:
        conn.close()
    return 0


def _selected(store, args):
    """Companies picked with --company/--index/--sector/--market, or None."""
    rows = []
    if getattr(args, "company", None):
        rows.extend(names.companies(store, _list(args.company)))
    for option, scheme in (("index", "indices"), ("sector", "sectors"), ("market", "markets")):
        value = getattr(args, option, None)
        if value:
            group, members = names.group_members(store, scheme, value)
            if not members:
                raise KapError(f"{group} has no known companies.")
            rows.extend(members)
    listing = getattr(args, "listing", None)
    if listing:
        key = names.fold(listing).replace(" ", "")
        wanted = "not_traded" if key in ("islemgormeyen", "nottraded", "gormeyen", "unlisted")             else "traded" if key in ("islemgoren", "traded", "goren", "listed") else None
        if wanted is None:
            raise KapError("--listing takes 'işlem gören' or 'işlem görmeyen'.")
        allowed = {r["mkk_member_oid"] for r in store.query(
            "SELECT mkk_member_oid FROM v_companies WHERE listing = ?", (wanted,))}
        rows = [r for r in rows if r["mkk_member_oid"] in allowed] if rows else             store.query("SELECT mkk_member_oid, title, stock_code, member_type, state "
                        "FROM v_companies WHERE listing = ?", (wanted,))
        if not rows:
            raise KapError("No company matches that selection.")
    if not rows:
        return None
    unique = {}
    for row in rows:
        unique.setdefault(row["mkk_member_oid"], row)
    return list(unique.values())


def _dispatch(args, store, pipeline):
    command = args.command
    if command == "init":
        print(f"{args.db} ready")
    elif command == "status":
        print(json.dumps(_status(store, args.db), ensure_ascii=False, indent=1))
    elif command == "schema":
        for (sql,) in store.conn.execute(
                "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' "
                "AND name NOT LIKE 'disclosure_search_%' ORDER BY type DESC, name"):
            print(sql + ";\n")
    elif command == "build":
        since = date.fromisoformat(args.since)
        years = names.years(args.years) if args.years else \
            list(range(since.year, date.today().year + 1))
        summary = pipeline.build(since, years, names.periods(args.periods),
                                 funds=not args.no_funds, details_limit=args.details,
                                 force=args.force, keep=args.keep)
        print(json.dumps(summary))
    elif command in ("update", "run"):
        print(json.dumps(pipeline.run(args.details, args.statements, funds=not args.no_funds)))
    elif command == "reference":
        pipeline.reference()
    elif command == "disclosures":
        pipeline.disclosures(args.since, args.until, funds=not args.no_funds,
                             initial_days=args.days)
    elif command == "details":
        chosen = _selected(store, args)
        pipeline.details(args.limit or None, names.disclosure_class(args.disclosure_class),
                         args.since, [c["mkk_member_oid"] for c in chosen] if chosen else None)
    elif command == "attachments":
        pipeline.attachments(args.dir, _list(args.ext) or None, args.limit or None, args.since,
                             names.disclosure_class(args.disclosure_class))
    elif command == "documents":
        pipeline.documents(args.limit or None, args.ocr, args.force)
    elif command == "statements":
        if args.new:
            pipeline.statements_new(args.limit)
            return 0
        if not args.year:
            raise KapError("--year is required unless --new is given.")
        chosen = _selected(store, args)
        for year in names.years(args.year):
            for period in names.periods(args.period):
                if chosen:
                    for row in chosen:
                        pipeline.statements_company(row["mkk_member_oid"], year, period,
                                                    args.force)
                else:
                    pipeline.statements_bulk(year, period, args.force, args.keep)
    elif command == "items":
        chosen = _selected(store, args)
        item_ids = names.items(store, _list(args.item), args.template) if args.item else None
        pipeline.items(names.years(args.year), names.periods(args.period), item_ids,
                       args.template, [c["mkk_member_oid"] for c in chosen] if chosen else None,
                       args.batch)
    elif command == "expected":
        pipeline.expected(args.since, args.until, funds=not args.no_funds)
    elif command == "ca":
        year = args.year or date.today().year
        months = names.years(args.month) if args.month else None  # same range syntax
        pipeline.ca([(year, m) for m in months] if months else None)
    elif command == "check":
        from .check import bundle_diff, contract_checks
        results = contract_checks(pipeline.client, date.today())
        _print_rows(results, args.format)
        if args.bundle:
            print(json.dumps(bundle_diff(pipeline.client), ensure_ascii=False, indent=1))
        return 0 if all(r["status"] == "ok" for r in results) else 2
    elif command == "find":
        _print_rows(names.search_all(store, args.text, args.limit), args.format)
    elif command == "company":
        _print_rows([_company_summary(store, names.company(store, args.name))], args.format)
    elif command == "financials":
        _print_rows(_financials(store, args), args.format)
    elif command == "news":
        _print_rows(_news(store, args), args.format)
    elif command == "calendar":
        _print_rows(_calendar(store, args), args.format)
    elif command == "search":
        if not store.has_fts:
            raise KapError("This SQLite build has no FTS5.")
        rows = store.query(
            "SELECT d.publish_time AS time, d.stock_code AS code, d.company_title AS company, "
            "d.title, snippet(disclosure_search, 2, '[', ']', '…', 12) AS excerpt, "
            "'https://www.kap.org.tr/tr/Bildirim/' || d.disclosure_index AS link "
            "FROM disclosure_search JOIN disclosures d "
            "ON d.disclosure_index = disclosure_search.rowid "
            "WHERE disclosure_search MATCH ? ORDER BY rank LIMIT ?", (args.text, args.limit))
        _print_rows(rows, args.format)
    return 0


def _status(store, path):
    state = {r["key"]: r["value"] for r in store.query(
        "SELECT key, value FROM etl_state WHERE key NOT LIKE 'statements.%' ORDER BY key")}
    periods = [r["key"].split(".", 2)[2].replace(".", "/") for r in store.query(
        "SELECT key FROM etl_state WHERE key LIKE 'statements.bulk.%' ORDER BY key")]
    return {"database": os.path.abspath(path),
            "size_mb": round(os.path.getsize(path) / 1048576, 1) if os.path.exists(path) else 0,
            "counts": store.counts(), "state": state, "market_archives_loaded": periods,
            "statement_periods": store.query(
                "SELECT year, period, COUNT(*) AS companies FROM statements "
                "GROUP BY year, period ORDER BY year DESC, period DESC LIMIT 12"),
            "recent_runs": store.query(
                "SELECT job, started_at, status, rows, requests, message "
                "FROM etl_runs ORDER BY run_id DESC LIMIT 10")}


def _company_summary(store, row):
    oid = row["mkk_member_oid"]
    full = store.query("SELECT * FROM companies WHERE mkk_member_oid = ?", (oid,))[0]
    raw = json.loads(full["raw"] or "{}")
    codes = [c.strip() for c in (full["stock_code"] or "").split(",") if c.strip()]
    groups = {}
    if codes:
        marks = ",".join("?" * len(codes))
        for g in store.query(f"SELECT scheme, group_name FROM company_groups "
                             f"WHERE stock_code IN ({marks}) ORDER BY scheme, group_name", codes):
            groups.setdefault(g["scheme"], []).append(g["group_name"])
    return {
        "code": full["stock_code"], "name": full["title"], "type": full["member_type"],
        "active": full["state"] == "A", "city": full["city"], "auditor": full["auditor"],
        "paid_capital": raw.get("paidCapital"), "indices": groups.get("indices", []),
        "sectors": groups.get("sectors", []), "markets": groups.get("markets", []),
        "statements": [f"{r['year']} {names.PERIOD_LABELS.get(r['period'], r['period'])}"
                       f" ({r['consolidation'] or '-'})" for r in store.query(
                           "SELECT year, period, consolidation FROM v_latest_statements "
                           "WHERE mkk_member_oid = ? ORDER BY year DESC, period DESC LIMIT 8",
                           (oid,))],
        "disclosures_loaded": store.query(
            "SELECT COUNT(*) AS n FROM disclosures WHERE mkk_member_oid = ?", (oid,))[0]["n"],
        "latest_disclosure": (store.query(
            "SELECT publish_time || '  ' || title AS t FROM disclosures "
            "WHERE mkk_member_oid = ? ORDER BY publish_time DESC LIMIT 1", (oid,))
            or [{"t": None}])[0]["t"],
    }


def _financials(store, args):
    row = names.company(store, args.name)
    oid = row["mkk_member_oid"]
    sql = "SELECT * FROM v_latest_statements WHERE mkk_member_oid = ?"
    params = [oid]
    if args.year:
        sql += " AND year = ?"
        params.append(names.years(args.year)[-1])
    if args.period:
        sql += " AND period = ?"
        params.append(names.periods(args.period)[-1])
    statements = store.query(sql + " ORDER BY year DESC, period DESC LIMIT 1", params)
    if not statements:
        raise KapError(f"No statements loaded for {row['stock_code']} {row['title']}. "
                       f"Run: statements --company {(row['stock_code'] or '').split(',')[0]} "
                       f"--year {args.year or date.today().year - 1} --period yıllık")
    statement = statements[0]
    if names.fold(args.table) in ("tumu", "all", "hepsi"):
        kinds = list(KIND_LABELS)
    else:
        kinds = []
        for part in _list(args.table):
            key = names.fold(part)
            kind = KINDS.get(key) or next((v for k, v in KINDS.items() if k.startswith(key)), None)
            if not kind:
                raise KapError(f"Unknown table '{part}'. Use bilanço, gelir, kapsamlı, nakit, "
                               "özkaynak or nazım.")
            kinds.append(kind)
    values = store.query(
        f"SELECT kind, row_order, label, footnote, column_label, value FROM statement_values "
        f"WHERE statement_id = ? AND kind IN ({','.join('?' * len(kinds))}) "
        f"ORDER BY kind, row_order, column_key", [statement["statement_id"]] + kinds)
    columns, lines = [], {}
    for v in values:
        column = v["column_label"] or "?"
        if column not in columns:
            columns.append(column)
        key = (kinds.index(v["kind"]), v["row_order"])
        line = lines.setdefault(key, {"table": KIND_LABELS[v["kind"]], "line": v["label"],
                                      "note": v["footnote"]})
        line[column] = v["value"]
    result = []
    for key in sorted(lines):
        line = lines[key]
        if args.all_rows or any(line.get(c) is not None for c in columns):
            result.append({k: line.get(k) for k in ["table", "line", "note"] + columns
                           if k in line or k in columns})
    unit = f"{statement['currency'] or ''} x{statement['scale'] or 1}"
    print(f"{row['stock_code']}  {row['title']}  {statement['year']} "
          f"{names.PERIOD_LABELS.get(statement['period'], statement['period'])}  "
          f"{statement['consolidation'] or ''}  ({unit})  "
          f"https://www.kap.org.tr/tr/Bildirim/{statement['disclosure_index']}", file=sys.stderr)
    return result


def _news(store, args):
    since = (date.today() - timedelta(days=args.days)).isoformat()
    sql = ("SELECT publish_time AS time, stock_code AS code, company_title AS company, "
           "title, summary, 'https://www.kap.org.tr/tr/Bildirim/' || disclosure_index AS link "
           "FROM disclosures WHERE publish_time >= ?")
    params = [since]
    if args.name:
        sql += " AND mkk_member_oid = ?"
        params.append(names.company(store, args.name)["mkk_member_oid"])
    cls = names.disclosure_class(args.disclosure_class)
    if cls:
        sql += " AND disclosure_class = ?"
        params.append(cls)
    return store.query(sql + " ORDER BY publish_time DESC LIMIT ?", params + [args.limit])


def _calendar(store, args):
    today = date.today().isoformat()
    until = (date.today() + timedelta(days=args.days)).isoformat()
    title_filter, params = "", []
    if args.name:
        row = names.company(store, args.name)
        title_filter = " AND title = ?"
        params = [row["title"]]
    rows = store.query(
        "SELECT substr(start_date, 1, 10) AS start, substr(end_date, 1, 10) AS end, "
        "code, title AS name, subject AS what, rule_type AS term FROM expected_filings "
        f"WHERE end_date >= ? AND start_date <= ?{title_filter} ORDER BY end_date, title",
        [today, until] + params)
    events = store.query(
        "SELECT event_date AS start, NULL AS end, NULL AS code, company_title AS name, "
        "event_type AS what, 'https://www.kap.org.tr/tr/Bildirim/' || disclosure_index AS term "
        f"FROM ca_events WHERE event_date BETWEEN ? AND ?"
        f"{' AND company_title = ?' if args.name else ''} ORDER BY event_date",
        [today, until] + params)
    return sorted(rows + events, key=lambda r: (r["end"] or r["start"] or ""))


if __name__ == "__main__":
    sys.exit(main())
