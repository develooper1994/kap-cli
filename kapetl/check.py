"""Detect KAP site changes before they silently break the pipeline.

``contract_checks`` calls each endpoint the pipeline depends on with a known
input and verifies the shape of the answer. ``bundle_diff`` reads the site's
JavaScript bundles and compares the API paths found there with the known list
in api-reference.json, so new or removed endpoints show up early. Neither
needs AI; when a check fails, the report says which call and which field.
"""

import json
import os
import re
from datetime import timedelta

from . import api, parse
from .client import KapError

REFERENCE_FILE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                              "api-reference.json")


def _need(rows, keys, label):
    if not isinstance(rows, list) or not rows:
        raise AssertionError(f"{label}: empty or not a list")
    missing = [k for k in keys if k not in rows[0]]
    if missing:
        raise AssertionError(f"{label}: missing fields {missing}")
    return rows


def _checks(client, today):
    state = {}

    def company_items():
        rows = _need(api.company_items(client, "IGS", "A"), [
            "mkkMemberOid", "kapMemberOid", "kapMemberTitle", "stockCode", "payIslemDurumu",
            "kapMemberType", "kapMemberState"], "company/items")
        state["member"] = next((r["mkkMemberOid"] for r in rows if r.get("stockCode") == "ASELS"),
                               rows[0]["mkkMemberOid"])
        return f"{len(rows)} listed companies"

    def disclosure_list():
        rows = _need(api.disclosure_list(client, today - timedelta(days=3), today),
                     ["disclosureBasic"], "disclosure/list/main")
        basic = rows[0]["disclosureBasic"]
        for key in ("disclosureIndex", "publishDate", "title", "disclosureClass", "mkkMemberOid"):
            if key not in basic:
                raise AssertionError(f"disclosureBasic lacks {key}")
        if parse.kap_datetime(basic["publishDate"]) == basic["publishDate"]:
            raise AssertionError(f"unknown date format {basic['publishDate']!r}")
        state["index"] = basic["disclosureIndex"]
        return f"{len(rows)} disclosures in 4 days"

    def disclosure_detail():
        detail = api.disclosure_detail(client, state["index"])
        for key in ("disclosure", "disclosureBody", "attachments"):
            if key not in detail:
                raise AssertionError(f"attachment-detail lacks {key}")
        if parse.kap_datetime(detail["disclosure"]["disclosureBasic"]["publishDate"]) is None:
            raise AssertionError("detail publishDate missing")
        return "body and attachment list present"

    def funds():
        rows = _need(api.fund_criteria(client, "YF", "Y"),
                     ["fundOid", "fundCode", "fundName", "mkkMemberOid"], "fund/criteria")
        return f"{len(rows)} active mutual funds"

    def subjects():
        _need(api.disclosure_subjects(client, "ALL", True),
              ["subjectOid", "subject", "disclosureClass"], "disclosure/subjects")
        return "ok"

    def items():
        rows = _need(api.statement_items(client, "GENERAL"), ["itemId", "websiteLabel"],
                     "compare-items-by-sector")
        return f"{len(rows)} items"

    def groups():
        content_type, content = api.group_list_export(client, "indices")
        members = parse.parse_group_list(content) if content.startswith(b"PK") else []
        if not any(group == "BIST 30" for group, *_ in members):
            raise AssertionError("indices list has no BIST 30 block")
        return f"{len(members)} index memberships"

    def sectors():
        pairs = parse.parse_sector_tree(api.sector_page(client))
        if not pairs:
            raise AssertionError("sectorTitles not found in the Sektorler page")
        return f"{len(pairs)} sectors"

    def statements():
        year, period = (today.year, (today.month - 1) // 3) if today.month > 3 else \
            (today.year - 1, 4)
        if period == 0:
            year, period = today.year - 1, 4
        for _ in range(4):
            if api.financial_period_exists(client, year, period):
                rows = api.financial_report_list(client, state["member"], year, period)
                return f"market archive for {year}/{period} exists; company list {type(rows).__name__}"
            year, period = (year, period - 1) if period > 1 else (year - 1, 4)
        raise AssertionError("no market archive in the last four periods")

    def statement_parser():
        # parse one company archive end to end
        import tempfile
        handle, path = tempfile.mkstemp(suffix=".zip")
        os.close(handle)
        try:
            for year in (today.year - 1, today.year - 2):
                api.financial_report_archive(client, state["member"], year, 4, path)
                for code, index, y, p, content in parse.iter_statement_archive(path):
                    parsed = parse.parse_statement(content)
                    kinds = {row["kind"] for row in parsed["rows"]}
                    labelled = sum(1 for row in parsed["rows"] for v in row["values"]
                                   if v["column_label"])
                    if "balance_sheet" not in kinds or not labelled:
                        raise AssertionError(f"statement {index}: kinds {sorted(kinds)}, "
                                             f"{labelled} labelled values")
                    return f"{code} {y}/{p}: {len(parsed['rows'])} rows, kinds {sorted(kinds)}"
        finally:
            os.remove(path)
        raise AssertionError("no statement XLS in the company archive")

    def expected():
        _need(api.expected_fund(client, today, today + timedelta(days=7), fund_types=("YF",)),
              ["fundCode", "subject", "startDate", "endDate"], "expected-disclosure-inquiry/fund")
        return "ok"

    def ca():
        rows = api.ca_calendar(client, today.year, today.month)
        if rows and "date" not in rows[0]:
            raise AssertionError("ca/allCa rows lack date")
        return f"{len(rows)} days with events"

    return [("company list", company_items), ("disclosure list", disclosure_list),
            ("disclosure detail", disclosure_detail), ("funds", funds),
            ("subjects", subjects), ("statement items", items), ("index lists", groups),
            ("sector tree", sectors), ("financial archives", statements),
            ("statement parser", statement_parser), ("expected filings", expected),
            ("corporate actions", ca)]


def contract_checks(client, today):
    """Run every check; returns rows of {check, status, detail}."""
    results = []
    for name, func in _checks(client, today):
        try:
            results.append({"check": name, "status": "ok", "detail": func()})
        except KapError as error:
            results.append({"check": name, "status": "blocked" if error.blocked else "error",
                            "detail": str(error)})
            if error.blocked:
                break
        except (AssertionError, KeyError, TypeError, ValueError, IndexError) as error:
            results.append({"check": name, "status": "changed", "detail": str(error)})
    return results


_CHUNK = re.compile(r'/_next/static/chunks/[A-Za-z0-9_.~-]+\.js')
_API = re.compile(r'["\'`]/?(api/[A-Za-z0-9_\-]+(?:/[A-Za-z0-9_\-]+)*)')


def _known_paths():
    try:
        with open(REFERENCE_FILE, encoding="utf-8") as file:
            entries = json.load(file)
    except (OSError, ValueError):
        return None
    known = set()
    for entry in entries:
        path = re.sub(r"^/(tr|en)/", "", entry.get("path", ""))
        if path.startswith("api/"):
            fixed = []
            for part in path.split("/"):
                if "{" in part:
                    break
                fixed.append(part)
            known.add("/".join(fixed))
    return known


def bundle_diff(client, pages=("", "Bildirim-Sorgu", "Sektorler")):
    """API paths found in the site's scripts compared with api-reference.json."""
    chunks = set()
    for page in pages:
        try:
            chunks.update(_CHUNK.findall(client.get_text(page)))
        except KapError:
            continue
    found = set()
    for chunk in sorted(chunks):
        try:
            content_type, content = client.get_bytes(chunk)
        except KapError:
            continue
        found.update(m for m in _API.findall(content.decode("utf-8", "replace"))
                     if m not in ("api", "api/"))
    known = _known_paths()
    if known is None:
        return {"scripts": len(chunks), "found": sorted(found),
                "note": "api-reference.json not found; listing paths only"}

    def covered(path):
        return any(path == k or path.startswith(k + "/") or k.startswith(path + "/")
                   for k in known)

    return {"scripts": len(chunks), "found": len(found),
            "new": sorted(p for p in found if not covered(p)),
            "not_seen": sorted(k for k in known
                               if not any(p == k or p.startswith(k + "/") or k.startswith(p + "/")
                                          for p in found))}
