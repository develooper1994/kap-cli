"""ETL jobs: pull from KAP with :mod:`kapetl.api`, load into :class:`kapetl.db.Store`.

Each job is safe to re-run. Incremental jobs keep a watermark in ``etl_state``
and start again a little before it, because KAP may add late rows to a day.
"""

import os
import re
import sys
import tempfile
from datetime import date, datetime, timedelta

from . import api, parse
from .client import KapError

DISCLOSURE_START = date(2009, 1, 1)
OVERLAP_DAYS = 2
REFERENCE_MAX_AGE_DAYS = 7
COMPANY_ARCHIVE_PAUSE = 2.0  # seconds before each per-company archive; KAP rate limits these


def _log(message):
    print(message, file=sys.stderr, flush=True)


def _period_end(year, period):
    """Last day of a reporting period (1..4 = March, June, September, December)."""
    month = 3 * int(period)
    following = date(int(year) + (month == 12), month % 12 + 1, 1)
    return following - timedelta(days=1)


def _date(value):
    if value is None or isinstance(value, date):
        return value
    return datetime.strptime(str(value)[:10], "%Y-%m-%d").date()


class Pipeline:
    def __init__(self, store, client, log=_log, today=None):
        self.store = store
        self.client = client
        self.log = log
        self.today = today or date.today()

    def _run(self, job, func, *args, **kwargs):
        run_id = self.store.start_run(job)
        before = getattr(self.client, "requests", 0)
        try:
            rows = func(*args, **kwargs) or 0
        except BaseException as error:
            self.store.commit()
            self.store.finish_run(run_id, "failed", 0, getattr(self.client, "requests", 0) - before,
                                  f"{type(error).__name__}: {error}")
            raise
        self.store.finish_run(run_id, "ok", rows, getattr(self.client, "requests", 0) - before)
        return rows

    # Reference ----------------------------------------------------------------

    def reference(self, member_types=api.MEMBER_TYPES, fund_types=api.FUND_TYPES):
        """Companies, funds, disclosure subjects and statement item lists."""
        return self._run("reference", self._reference, member_types, fund_types)

    def _reference(self, member_types, fund_types):
        total = 0
        for member_type in member_types:
            for state in ("P", "A"):  # active last, so it wins ties
                rows = api.company_items(self.client, member_type, state)
                total += self.store.upsert_companies(rows, member_type, state)
        for fund_type in fund_types:
            founders = {f.get("mkkMemberOid"): f.get("title")
                        for f in api.fund_founders(self.client, fund_type)}
            for state in ("Y", "T"):
                rows = api.fund_criteria(self.client, fund_type, state)
                for row in rows:
                    row.setdefault("title", founders.get(row.get("mkkMemberOid")))
                total += self.store.upsert_funds(rows)
        for kind in api.GROUP_LISTS:
            content_type, content = api.group_list_export(self.client, kind)
            if not content.startswith(b"PK"):
                self.log(f"reference: {kind} list is not an XLSX file; skipped")
                continue
            total += self.store.replace_groups(kind, parse.parse_group_list(content))
        try:
            total += self.store.replace_sector_tree(
                parse.parse_sector_tree(api.sector_page(self.client)))
        except KapError as error:
            self.log(f"reference: sector tree skipped: {error}")
        for company in (True, False):
            total += self.store.upsert_subjects(
                api.disclosure_subjects(self.client, "ALL", company), company)
        for sector in api.STATEMENT_SECTORS:
            total += self.store.upsert_statement_items(
                api.statement_items(self.client, sector), sector)
        self.store.link_statements()
        self.store.set_state("reference.loaded_on", self.today.isoformat())
        self.store.commit()
        self.log(f"reference: {total} rows")
        return total

    def reference_if_stale(self):
        loaded = _date(self.store.get_state("reference.loaded_on"))
        if loaded is None or (self.today - loaded).days >= REFERENCE_MAX_AGE_DAYS:
            return self.reference()
        return 0

    # Disclosures ------------------------------------------------------------

    def disclosures(self, start=None, end=None, funds=True, initial_days=30):
        """Disclosure metadata, 91 days per request. Without ``start`` it
        continues from the watermark (or the last ``initial_days`` days)."""
        return self._run("disclosures", self._disclosures, _date(start), _date(end), funds,
                         initial_days)

    def _disclosures(self, start, end, funds, initial_days):
        end = end or self.today
        total = 0
        streams = [("companies", {"member_types": api.MEMBER_TYPES + ("DDK",)})]
        if funds:
            streams.append(("funds", {"fund_types": api.FUND_TYPES}))
        for name, kwargs in streams:
            key = f"disclosures.{name}.until"
            first = start
            if first is None:
                mark = _date(self.store.get_state(key))
                first = (mark - timedelta(days=OVERLAP_DAYS)) if mark else \
                    end - timedelta(days=initial_days - 1)
            first = max(first, DISCLOSURE_START)
            cursor = first
            while cursor <= end:
                stop = min(end, cursor + timedelta(days=api.MAX_LIST_DAYS - 1))
                rows = api.disclosure_list(self.client, cursor, stop, **kwargs)
                count = self.store.upsert_disclosures(rows)
                covered = _date(self.store.get_state(f"disclosures.{name}.from"))
                if covered is None or cursor < covered:
                    self.store.set_state(f"disclosures.{name}.from", cursor.isoformat())
                total += count
                mark = _date(self.store.get_state(key))
                if start is None or mark is None or stop > mark:
                    self.store.set_state(key, stop.isoformat())
                self.store.commit()
                self.log(f"disclosures/{name} {cursor}..{stop}: {count}")
                cursor = stop + timedelta(days=1)
        return total

    def details(self, limit=200, disclosure_class=None, since=None, member_oids=None):
        """Body text and attachment list for disclosures not loaded yet, newest first."""
        return self._run("details", self._details, limit, disclosure_class, _date(since),
                         member_oids)

    def _details(self, limit, disclosure_class, since, member_oids):
        sql = "SELECT disclosure_index FROM disclosures WHERE detail_loaded_at IS NULL"
        params = []
        if disclosure_class:
            sql += " AND disclosure_class = ?"
            params.append(disclosure_class)
        if since:
            sql += " AND publish_time >= ?"
            params.append(since.isoformat())
        if member_oids:
            sql += f" AND mkk_member_oid IN ({','.join('?' * len(member_oids))})"
            params.extend(member_oids)
        sql += " ORDER BY publish_time DESC"
        if limit:
            sql += f" LIMIT {int(limit)}"
        indexes = [row[0] for row in self.store.conn.execute(sql, params)]
        done = 0
        for position, index in enumerate(indexes, 1):
            try:
                self.store.store_detail(api.disclosure_detail(self.client, index))
                done += 1
            except KapError as error:
                if error.status != 500:
                    raise
                self.store.conn.execute(
                    "UPDATE disclosures SET detail_loaded_at = 'unavailable' "
                    "WHERE disclosure_index = ?", (index,))
            if position % 25 == 0:
                self.store.commit()
                self.log(f"details: {position}/{len(indexes)}")
        self.store.commit()
        self.log(f"details: {done} loaded")
        return done

    def attachments(self, directory, extensions=None, limit=100, since=None,
                    disclosure_class=None):
        """Download attachment files listed by ``details`` into ``directory``."""
        return self._run("attachments", self._attachments, directory, extensions, limit,
                         _date(since), disclosure_class)

    def _attachments(self, directory, extensions, limit, since, disclosure_class):
        sql = ("SELECT a.obj_id, a.disclosure_index, a.file_name FROM attachments a "
               "JOIN disclosures d USING (disclosure_index) WHERE a.local_path IS NULL")
        params = []
        if extensions:
            sql += f" AND lower(a.file_extension) IN ({','.join('?' * len(extensions))})"
            params.extend(e.lower().lstrip(".") for e in extensions)
        if since:
            sql += " AND d.publish_time >= ?"
            params.append(since.isoformat())
        if disclosure_class:
            sql += " AND d.disclosure_class = ?"
            params.append(disclosure_class)
        sql += " ORDER BY d.publish_time DESC"
        if limit:
            sql += f" LIMIT {int(limit)}"
        done = 0
        for obj_id, index, file_name in self.store.conn.execute(sql, params).fetchall():
            folder = os.path.join(directory, str(index))
            os.makedirs(folder, exist_ok=True)
            safe = re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", file_name or obj_id).strip(" .") or obj_id
            path = os.path.join(folder, f"{obj_id[:8]}_{safe}")
            if not os.path.exists(path):
                api.attachment(self.client, obj_id, path)
            self.store.set_attachment_path(obj_id, path)
            self.store.commit()
            done += 1
        self.log(f"attachments: {done} files")
        return done

    def documents(self, limit=100, use_ocr=False, force=False):
        """Identify downloaded attachments, extract text, classify the report
        type and pull known fields (offline; run ``attachments`` first)."""
        return self._run("documents", self._documents, limit, use_ocr, force)

    def _documents(self, limit, use_ocr, force):
        from . import documents
        sql = ("SELECT a.obj_id, a.disclosure_index, a.file_name, a.local_path, d.title, "
               "d.summary FROM attachments a LEFT JOIN disclosures d USING (disclosure_index) "
               "LEFT JOIN documents x ON x.obj_id = a.obj_id WHERE a.local_path IS NOT NULL")
        if not force:
            sql += " AND (x.obj_id IS NULL" + (" OR x.needs_ocr = 1)" if use_ocr else ")")
        sql += " ORDER BY d.publish_time DESC"
        if limit:
            sql += f" LIMIT {int(limit)}"
        done = 0
        for obj_id, index, file_name, path, title, summary in \
                self.store.conn.execute(sql).fetchall():
            try:
                with open(path, "rb") as file:
                    content = file.read()
            except OSError as error:
                self.log(f"documents: {path}: {error}")
                continue
            result = documents.analyse(content, file_name=file_name, title=title,
                                       subject=summary, use_ocr=use_ocr)
            self.store.store_document(obj_id, index, result)
            done += 1
            if done % 20 == 0:
                self.store.commit()
        self.store.commit()
        self.log(f"documents: {done} analysed")
        return done

    # Financial statements -----------------------------------------------------

    def load_statement_archive(self, path, source, force=False, member_oid=None):
        """Parse every statement XLS in a KAP ZIP and store it."""
        loaded = 0
        for code, index, year, period, content in parse.iter_statement_archive(path):
            if not force and self.store.has_statement(index):
                continue
            try:
                parsed = parse.parse_statement(content)
            except Exception as error:  # one bad file must not stop a 700-file archive
                self.log(f"statements: {code} {index} could not be parsed: {error}")
                continue
            self.store.store_statement(index, code, year, period, parsed, source, member_oid)
            loaded += 1
            if loaded % 50 == 0:
                self.store.commit()
        self.store.commit()
        return loaded

    def statements_bulk(self, year, period, force=False, keep=None):
        """All companies' statements for one period from the market-wide ZIP."""
        return self._run("statements_bulk", self._statements_bulk, int(year), int(period),
                         force, keep)

    def _statements_bulk(self, year, period, force, keep):
        if not api.financial_period_exists(self.client, year, period):
            self.log(f"statements: no archive for {year}/{period}")
            return 0
        handle, path = tempfile.mkstemp(suffix=".zip", prefix=f"kap_{year}_{period}_")
        os.close(handle)
        try:
            size = api.financial_period_archive(self.client, year, period, path)
            self.log(f"statements: downloaded {year}/{period} ({size // 1024} KB)")
            loaded = self.load_statement_archive(path, f"bulk:{year}/{period}", force)
            self.store.set_state(f"statements.bulk.{year}.{period}", self.today.isoformat())
            self.store.commit()
            if keep:
                os.makedirs(keep, exist_ok=True)
                os.replace(path, os.path.join(keep, f"kap_statements_{year}_{period}.zip"))
        finally:
            if os.path.exists(path):
                os.remove(path)
        self.log(f"statements {year}/{period}: {loaded} statements")
        return loaded

    def statements_company(self, member_oid, year, period, force=False):
        """One company's statements for one period."""
        return self._run("statements_company", self._statements_company, member_oid,
                         int(year), int(period), force)

    def _statements_company(self, member_oid, year, period, force):
        if hasattr(self.client, "pause"):
            self.client.pause(COMPANY_ARCHIVE_PAUSE)
        handle, path = tempfile.mkstemp(suffix=".zip", prefix="kap_company_")
        os.close(handle)
        try:
            api.financial_report_archive(self.client, member_oid, year, period, path)
            try:
                return self.load_statement_archive(path, f"company:{member_oid}", force,
                                                   member_oid)
            except parse.zipfile.BadZipFile:
                return 0
        finally:
            os.remove(path)

    def statements_new(self, limit=50):
        """Statements for financial-report disclosures that have none stored yet."""
        return self._run("statements_new", self._statements_new, limit)

    def _statements_new(self, limit):
        rows = self.store.conn.execute(
            "SELECT d.mkk_member_oid, d.year, d.period, MAX(d.publish_time) FROM disclosures d "
            "LEFT JOIN statements s USING (disclosure_index) "
            "WHERE d.disclosure_class = 'FR' AND s.statement_id IS NULL "
            "AND d.mkk_member_oid IS NOT NULL AND d.year IS NOT NULL AND d.fund_type IS NULL "
            "AND d.period IN ('1','2','3','4') "
            "GROUP BY d.mkk_member_oid, d.year, d.period "
            "ORDER BY MAX(d.publish_time) DESC LIMIT ?", (int(limit),)).fetchall()
        loaded = 0
        for member_oid, year, period, latest in rows:
            key = f"statements.tried.{member_oid}.{year}.{period}"
            if self.store.get_state(key) == latest:
                continue  # already tried; the archive did not contain this disclosure
            try:
                loaded += self._statements_company(member_oid, year, int(period), False)
            except KapError as error:
                if error.blocked:
                    self.log("statements: KAP is limiting requests; stopped here. "
                             "Run the same command later to continue.")
                    break
                self.log(f"statements: {member_oid} {year}/{period} skipped: {error}")
                continue
            self.store.set_state(key, latest)
            self.store.commit()
        self.log(f"statements: {loaded} new statements")
        return loaded

    def items(self, years, periods, item_ids=None, sector="GENERAL", member_oids=None,
              batch=25):
        """Selected statement items for many companies via compareItems XLSX."""
        return self._run("items", self._items, years, periods, item_ids, sector, member_oids,
                         batch)

    def _items(self, years, periods, item_ids, sector, member_oids, batch):
        labels = {row["label"]: row["item_id"] for row in self.store.query(
            "SELECT item_id, label FROM statement_items WHERE sector = ?", (sector,))}
        if not labels:
            rows = api.statement_items(self.client, sector)
            self.store.upsert_statement_items(rows, sector)
            labels = {r["websiteLabel"]: r["itemId"] for r in rows}
        item_ids = list(item_ids or labels.values())
        if member_oids:
            marks = ",".join("?" * len(member_oids))
            members = self.store.query(
                f"SELECT mkk_member_oid, title FROM companies WHERE mkk_member_oid IN ({marks})",
                list(member_oids))
        else:
            members = self.store.query(
                "SELECT mkk_member_oid, title FROM companies "
                "WHERE member_type = 'IGS' AND state = 'A' ORDER BY stock_code")
        if not members:
            raise KapError("No companies are loaded. Run the reference job first.")
        titles = {m["title"]: m["mkk_member_oid"] for m in members}
        total = 0
        item_chunk = 40
        for start in range(0, len(members), batch):
            group = [(m["mkk_member_oid"], m["title"]) for m in members[start:start + batch]]
            for item_start in range(0, len(item_ids), item_chunk):
                content = api.statement_item_export(
                    self.client, group, years, periods, item_ids[item_start:item_start + item_chunk],
                    sector)
                records = parse.parse_item_export(content, labels)
                total += self.store.upsert_item_values(records, sector, titles)
            self.store.commit()
            self.log(f"items: {min(start + batch, len(members))}/{len(members)} companies")
        return total

    # Calendars --------------------------------------------------------------

    def expected(self, start=None, end=None, funds=True):
        """Expected filings (filing windows) for companies and funds."""
        return self._run("expected", self._expected, _date(start), _date(end), funds)

    def _expected(self, start, end, funds):
        start = start or self.today
        end = end or start + timedelta(days=30)
        total = 0
        for member_type in api.MEMBER_TYPES:  # several types in one request return nothing
            total += self.store.upsert_expected(
                api.expected_company(self.client, start, end, member_types=(member_type,)),
                "company")
        if funds:
            total += self.store.upsert_expected(
                api.expected_fund(self.client, start, end, fund_types=api.FUND_TYPES), "fund")
        self.store.commit()
        self.log(f"expected {start}..{end}: {total}")
        return total

    def ca(self, months=None):
        """Corporate action calendar for (year, month) pairs; default: this and next month."""
        if months is None:
            first = self.today.replace(day=1)
            following = (first + timedelta(days=32)).replace(day=1)
            months = [(first.year, first.month), (following.year, following.month)]
        return self._run("ca", self._ca, months)

    def _ca(self, months):
        total = 0
        for year, month in months:
            total += self.store.upsert_ca(api.ca_calendar(self.client, year, month))
        self.store.commit()
        self.log(f"ca: {total} events")
        return total

    # Offline database -----------------------------------------------------------

    def build(self, since, years, periods=(1, 2, 3, 4), funds=True, details_limit=0,
              force=False, keep=None):
        """Create or extend an offline database. Safe to stop and run again:
        finished market archives and covered disclosure dates are skipped."""
        since = _date(since)
        periods_to_load = sum(1 for y in years for p in periods
                              if _period_end(y, p) <= self.today)
        days = (self.today - since).days + 1
        self.log(f"build: about {days // 91 + 1} disclosure requests per stream, up to "
                 f"{periods_to_load} market archives (~25 MB each) and ~50 reference requests. "
                 f"Requests are paced; interrupt any time and run again to resume.")
        summary = {"reference": self.reference_if_stale() if not force else self.reference()}
        summary["disclosures"] = 0
        for name in ("companies", "funds") if funds else ("companies",):
            covered = _date(self.store.get_state(f"disclosures.{name}.from"))
            if covered is not None and since < covered:
                # fill the older gap, then continue from the watermark below
                summary["disclosures"] += self._run(
                    "disclosures", self._disclosures_stream, name, since,
                    covered - timedelta(days=1))
        summary["disclosures"] += self.disclosures(
            start=None if self.store.get_state("disclosures.companies.until") else since,
            funds=funds)
        loaded = 0
        for year in years:
            for period in periods:
                if _period_end(year, period) > self.today:
                    continue
                if not force and self.store.get_state(f"statements.bulk.{year}.{period}"):
                    continue
                loaded += self.statements_bulk(year, period, force, keep)
        summary["statements"] = loaded + self.statements_new(limit=200)
        if details_limit:
            summary["details"] = self.details(limit=details_limit, since=since)
        summary["expected"] = self.expected(funds=funds)
        summary["ca"] = self.ca()
        self.log(f"build: {summary}")
        return summary

    def _disclosures_stream(self, name, start, end):
        kwargs = {"member_types": api.MEMBER_TYPES + ("DDK",)} if name == "companies"             else {"fund_types": api.FUND_TYPES}
        total = 0
        cursor = start
        while cursor <= end:
            stop = min(end, cursor + timedelta(days=api.MAX_LIST_DAYS - 1))
            count = self.store.upsert_disclosures(
                api.disclosure_list(self.client, cursor, stop, **kwargs))
            total += count
            covered = _date(self.store.get_state(f"disclosures.{name}.from"))
            if covered is None or cursor < covered:
                self.store.set_state(f"disclosures.{name}.from", cursor.isoformat())
            self.store.commit()
            self.log(f"disclosures/{name} {cursor}..{stop}: {count}")
            cursor = stop + timedelta(days=1)
        return total

    # Daily run ----------------------------------------------------------------

    def run(self, details_limit=500, statements_limit=50, funds=True):
        """The incremental daily job."""
        summary = {
            "reference": self.reference_if_stale(),
            "disclosures": self.disclosures(funds=funds),
            "details": self.details(limit=details_limit,
                                    since=self.today - timedelta(days=OVERLAP_DAYS + 7)),
            "statements": self.statements_new(limit=statements_limit),
            "expected": self.expected(funds=funds),
            "ca": self.ca(),
        }
        self.log(f"run: {summary}")
        return summary
