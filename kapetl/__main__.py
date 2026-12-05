"""Command line: ``python -m kapetl --db kap.sqlite <command>``."""

import argparse
import csv
import json
import os
import sys
from datetime import date

from . import __version__, api
from .client import KapClient, KapError
from .db import Store
from .pipeline import Pipeline


def _ints(text):
    values = []
    for part in str(text).split(","):
        if "-" in part:
            low, high = part.split("-", 1)
            values.extend(range(int(low), int(high) + 1))
        elif part:
            values.append(int(part))
    return values


def _list(text):
    return [part.strip() for part in (text or "").split(",") if part.strip()]


def _member_oids(store, codes):
    """Accept stock codes or mkkMemberOids."""
    oids = []
    for code in codes:
        if len(code) == 32 and all(c in "0123456789abcdefABCDEF" for c in code):
            oids.append(code.lower())
            continue
        rows = store.query("SELECT mkk_member_oid FROM companies WHERE stock_code = ? "
                           "OR ',' || REPLACE(stock_code, ' ', '') || ',' LIKE ?",
                           (code.upper(), f"%,{code.upper()},%"))
        if not rows:
            raise KapError(f"Unknown stock code {code}. Run the reference job first.")
        oids.append(rows[0]["mkk_member_oid"])
    return oids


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
        cells = [[("" if r[c] is None else " ".join(str(r[c]).split()))[:60] for c in columns]
                 for r in rows]
        widths = [max(len(c), *(len(row[i]) for row in cells)) for i, c in enumerate(columns)]
        print("  ".join(c.ljust(w) for c, w in zip(columns, widths)))
        for row in cells:
            print("  ".join(v.ljust(w) for v, w in zip(row, widths)))


def build_parser():
    parser = argparse.ArgumentParser(
        prog="python -m kapetl",
        description="Browserless ETL for public KAP data into SQLite.")
    parser.add_argument("--db", default=os.environ.get("KAPETL_DB", "kap.sqlite"),
                        help="SQLite file (default: $KAPETL_DB or kap.sqlite)")
    parser.add_argument("--lang", choices=("tr", "en"), default="tr")
    parser.add_argument("--interval", type=float, default=0.5,
                        help="minimum seconds between requests (default 0.5)")
    parser.add_argument("--quiet", action="store_true", help="no progress on stderr")
    parser.add_argument("--version", action="version", version=__version__)
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("init", help="create the database schema")
    sub.add_parser("status", help="row counts, watermarks and recent runs")
    sub.add_parser("schema", help="print the database schema")

    sub.add_parser("reference", help="companies, funds, subjects, statement items")

    p = sub.add_parser("disclosures", help="disclosure metadata (incremental by default)")
    p.add_argument("--since", help="YYYY-MM-DD; default: continue from the watermark")
    p.add_argument("--until", help="YYYY-MM-DD; default: today")
    p.add_argument("--days", type=int, default=30, help="first run: how many days back")
    p.add_argument("--no-funds", action="store_true")

    p = sub.add_parser("details", help="disclosure bodies and attachment lists")
    p.add_argument("--limit", type=int, default=200, help="0 for no limit")
    p.add_argument("--class", dest="disclosure_class", choices=api.DISCLOSURE_CLASSES)
    p.add_argument("--since", help="YYYY-MM-DD")
    p.add_argument("--stock", help="comma separated stock codes")

    p = sub.add_parser("attachments", help="download attachment files")
    p.add_argument("--dir", default="kap_files")
    p.add_argument("--ext", help="comma separated, e.g. pdf,xlsx")
    p.add_argument("--limit", type=int, default=100, help="0 for no limit")
    p.add_argument("--since", help="YYYY-MM-DD")
    p.add_argument("--class", dest="disclosure_class", choices=api.DISCLOSURE_CLASSES)

    p = sub.add_parser("statements", help="full financial statements")
    p.add_argument("--year", help="e.g. 2025 or 2023-2025")
    p.add_argument("--period", default="1-4", help="1-4 (3, 6, 9, 12 months)")
    p.add_argument("--stock", help="comma separated stock codes; default: whole market ZIP")
    p.add_argument("--new", action="store_true",
                   help="only for loaded FR disclosures without statements")
    p.add_argument("--limit", type=int, default=50, help="with --new")
    p.add_argument("--force", action="store_true", help="reload stored statements")
    p.add_argument("--keep", help="folder to keep the downloaded market ZIPs")

    p = sub.add_parser("items", help="statement items for many companies (compareItems)")
    p.add_argument("--year", required=True)
    p.add_argument("--period", default="1-4")
    p.add_argument("--item", help="comma separated item ids, e.g. ifrs-full_Assets")
    p.add_argument("--sector", choices=api.STATEMENT_SECTORS, default="GENERAL")
    p.add_argument("--stock", help="comma separated stock codes; default: all active IGS")
    p.add_argument("--batch", type=int, default=25)

    p = sub.add_parser("expected", help="expected filings")
    p.add_argument("--since", help="YYYY-MM-DD; default today")
    p.add_argument("--until", help="YYYY-MM-DD; default since + 30 days")
    p.add_argument("--no-funds", action="store_true")

    p = sub.add_parser("ca", help="corporate action calendar")
    p.add_argument("--year", type=int)
    p.add_argument("--month", help="e.g. 12 or 1-12")

    p = sub.add_parser("run", help="daily incremental run")
    p.add_argument("--details-limit", type=int, default=500)
    p.add_argument("--statements-limit", type=int, default=50)
    p.add_argument("--no-funds", action="store_true")

    p = sub.add_parser("sql", help="run a read-only SQL query")
    p.add_argument("query")
    p.add_argument("--format", choices=("table", "json", "jsonl", "csv"), default="json")

    p = sub.add_parser("search", help="full-text search in loaded disclosure bodies")
    p.add_argument("text")
    p.add_argument("--limit", type=int, default=20)
    p.add_argument("--format", choices=("table", "json", "jsonl", "csv"), default="table")
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    log = (lambda message: None) if args.quiet else None
    try:
        if args.command == "sql":
            return _sql(args)
        with Store(args.db) as store:
            client = KapClient(lang=args.lang, min_interval=args.interval)
            pipeline = Pipeline(store, client, **({"log": log} if log else {}))
            return _dispatch(args, store, pipeline) or 0
    except KapError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("interrupted", file=sys.stderr)
        return 130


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


def _dispatch(args, store, pipeline):
    command = args.command
    if command == "init":
        print(f"{args.db} ready")
    elif command == "status":
        status = {"database": os.path.abspath(args.db), "counts": store.counts(),
                  "state": {r["key"]: r["value"] for r in store.query(
                      "SELECT key, value FROM etl_state WHERE key NOT LIKE 'statements.tried.%' "
                      "ORDER BY key")},
                  "recent_runs": store.query(
                      "SELECT job, started_at, finished_at, status, rows, requests, message "
                      "FROM etl_runs ORDER BY run_id DESC LIMIT 10")}
        print(json.dumps(status, ensure_ascii=False, indent=1))
    elif command == "schema":
        for (sql,) in store.conn.execute(
                "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' "
                "AND name NOT LIKE 'disclosure_search_%' ORDER BY type DESC, name"):
            print(sql + ";\n")
    elif command == "reference":
        pipeline.reference()
    elif command == "disclosures":
        pipeline.disclosures(args.since, args.until, funds=not args.no_funds,
                             initial_days=args.days)
    elif command == "details":
        pipeline.details(args.limit or None, args.disclosure_class, args.since,
                         [s.upper() for s in _list(args.stock)] or None)
    elif command == "attachments":
        pipeline.attachments(args.dir, _list(args.ext) or None, args.limit or None, args.since,
                             args.disclosure_class)
    elif command == "statements":
        if args.new:
            pipeline.statements_new(args.limit)
            return 0
        if not args.year:
            raise KapError("--year is required unless --new is given.")
        periods = _ints(args.period)
        oids = _member_oids(store, _list(args.stock)) if args.stock else None
        for year in _ints(args.year):
            for period in periods:
                if oids:
                    for oid in oids:
                        pipeline.statements_company(oid, year, period, args.force)
                else:
                    pipeline.statements_bulk(year, period, args.force, args.keep)
    elif command == "items":
        oids = _member_oids(store, _list(args.stock)) if args.stock else None
        pipeline.items(_ints(args.year), _ints(args.period), _list(args.item) or None,
                       args.sector, oids, args.batch)
    elif command == "expected":
        pipeline.expected(args.since, args.until, funds=not args.no_funds)
    elif command == "ca":
        today = date.today()
        year = args.year or today.year
        months = _ints(args.month) if args.month else None
        pipeline.ca([(year, m) for m in months] if months else None)
    elif command == "run":
        summary = pipeline.run(args.details_limit, args.statements_limit,
                               funds=not args.no_funds)
        print(json.dumps(summary))
    elif command == "search":
        if not store.has_fts:
            raise KapError("This SQLite build has no FTS5.")
        rows = store.query(
            "SELECT d.disclosure_index, d.publish_time, d.stock_code, d.title, "
            "snippet(disclosure_search, 2, '[', ']', '…', 12) AS excerpt "
            "FROM disclosure_search JOIN disclosures d ON d.disclosure_index = disclosure_search.rowid "
            "WHERE disclosure_search MATCH ? ORDER BY rank LIMIT ?", (args.text, args.limit))
        _print_rows(rows, args.format)
    return 0


if __name__ == "__main__":
    sys.exit(main())
