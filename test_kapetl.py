import contextlib
import email.message
import io
import json
import os
import tempfile
import unittest
import zipfile
from datetime import date
from urllib.error import HTTPError, URLError

from kapetl import api, parse
from kapetl.__main__ import main
from kapetl.client import KapClient, KapError, unwrap_java_bytes
from kapetl.db import Store
from kapetl.pipeline import OVERLAP_DAYS, Pipeline

ROLE = "finance_role_210015"


def label_row(order, label, cells, footnote=None, abstract=False):
    """One data row: nested label table, optional footnote, value cells (key, title, text)."""
    note = ('<td class="taxonomy-footnote-cell"><div><div class="taxonomy-footnote-value">'
            f'{footnote}</div></div></td>') if footnote else ""
    values = ""
    for key, title, text in cells:
        attr = f' title="{title}"' if title else ""
        values += (f'<td class="taxonomy-context-value col-order-class-{key}"><div>'
                   f'<div class="gwt-Label"{attr}>{text}</div></div></td>')
    return (f'<tr class="{ROLE}-row-{order}{" abstract-row" if abstract else ""}">'
            '<td class="taxonomy-field-title"><table class="taxonomy-title-panel verboseLabel">'
            f'<tbody><tr><td><div class="gwt-Label">{label}</div></td><td></td></tr></tbody></table></td>'
            f'{note}{values}</tr>')


def header_cell(text, span=1):
    return (f'<td colspan="{span}" class="context-header taxonomy-dimensional-header-cell">'
            f'<div><div>{text}</div></div></td>')


def statement(header_rows, data_rows):
    return ("<html><body><h1>ABC A.Ş.</h1><h1>Finansal Rapor</h1>"
            "<div>Gönderim Tarihi:22.04.2026 18:23:26</div><div>Bildirim Tipi:FR</div>"
            "<div>Yıl:2026</div><div>Periyot:1</div>"
            '<table class="financial-header-table"><tbody>'
            '<tr><td class="financial-header-title">Sunum Para Birimi</td><td>1.000 TL</td></tr>'
            '<tr><td class="financial-header-title">Finansal Tablo Niteliği</td><td>Konsolide</td></tr>'
            f'</tbody></table><table class="financial-table tbl_{ROLE}"><tbody>'
            + "".join(header_rows) + "".join(data_rows) + "</tbody></table></body></html>")


SINGLE = statement(
    ['<tr><td colspan="3"></td>' + header_cell("Cari Dönem<br>31.03.2026") +
     header_cell("Önceki Dönem<br>31.12.2025") + "</tr>"],
    [label_row(3, "VARLIKLAR", [], abstract=True),
     label_row(4, "Nakit ve Nakit Benzerleri",
               [(4, "29086476", "29.086.476"), (5, "(1.234)", "(1.234)")], footnote="5")])
TWO_LEVEL = statement(
    ['<tr><td colspan="3"></td>' + header_cell("Cari Dönem<br>31.03.2026", 3) +
     header_cell("Önceki Dönem<br>31.12.2025", 3) + "</tr>",
     '<tr><td colspan="3"></td>' + "".join(header_cell(h) for h in ("TP", "YP", "Toplam") * 2) + "</tr>"],
    [label_row(4, "Nakit", [(4, "10598", "10.598"), (5, "", ""), (6, "10598", "10.598"),
                            (7, "10693", "10.693"), (8, "", ""), (9, "10693", "10.693")])])


class ParseTests(unittest.TestCase):
    def test_tr_number(self):
        cases = {"29.086.476": 29086476.0, "(1.234)": -1234.0, "-12,5": -12.5, "1.5": 1.5,
                 "": None, "-": None, None: None, "1.234,5": 1234.5, "abc": None}
        for text, expected in cases.items():
            self.assertEqual(parse.tr_number(text), expected, text)

    def test_scale_of(self):
        self.assertEqual(parse.scale_of("1.000 TL"), ("TL", 1000))
        self.assertEqual(parse.scale_of("TL"), ("TL", 1))
        self.assertEqual(parse.scale_of("1000TL"), ("TL", 1000))
        self.assertEqual(parse.scale_of(""), (None, None))

    def test_kap_datetime(self):
        self.assertEqual(parse.kap_datetime("04.12.2026 23:27:01"), "2026-12-04 23:27:01")
        self.assertEqual(parse.kap_datetime("2026.12.04 23:27:01"), "2026-12-04 23:27:01")
        self.assertEqual(parse.kap_datetime("02.12.2026"), "2026-12-02 00:00:00")
        self.assertEqual(parse.kap_datetime("2026/12/02"), "2026-12-02 00:00:00")
        self.assertIsNone(parse.kap_datetime(None))
        self.assertEqual(parse.kap_datetime("garbage"), "garbage")

    def test_statement_kind(self):
        for role, kind in (("finance_role_210015", "balance_sheet"),
                           ("finance_role_210500", "off_balance_sheet"),
                           ("finance_role_420000", "comprehensive_income"),
                           ("finance_role_310000", "income_statement"),
                           ("finance_role_990000", "other"), (None, "other")):
            self.assertEqual(parse.statement_kind(role), kind, role)

    def test_parse_statement_single_level(self):
        parsed = parse.parse_statement(SINGLE.encode("utf-8"))
        meta = parsed["meta"]
        self.assertEqual((meta["currency"], meta["scale"], meta["consolidation"]),
                         ("TL", 1000, "Konsolide"))
        self.assertEqual((meta["year"], meta["period"]), (2026, 1))
        self.assertEqual(meta["publish_time"], "2026-04-22 18:23:26")
        abstract, row = parsed["rows"]
        self.assertTrue(abstract["abstract"])
        self.assertEqual(row["kind"], "balance_sheet")
        self.assertEqual(row["label"], "Nakit ve Nakit Benzerleri")
        self.assertEqual(row["footnote"], "5")
        self.assertEqual([v["column_label"] for v in row["values"]],
                         ["Cari Dönem 31.03.2026", "Önceki Dönem 31.12.2025"])
        self.assertEqual([v["value"] for v in row["values"]], [29086476.0, -1234.0])

    def test_parse_statement_two_level(self):
        row = parse.parse_statement(TWO_LEVEL)["rows"][0]
        self.assertEqual([v["column_label"] for v in row["values"]],
                         [f"{p} / {s}" for p in ("Cari Dönem 31.03.2026", "Önceki Dönem 31.12.2025")
                          for s in ("TP", "YP", "Toplam")])
        self.assertEqual([v["value"] for v in row["values"]],
                         [10598.0, None, 10598.0, 10693.0, None, 10693.0])


def make_zip(entries):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for name, data in entries:
            z.writestr(name, data)
    return buf.getvalue()


def xlsx(rows):
    strings, cells = [], []
    for r, row in enumerate(rows, 1):
        parts = []
        for c, text in enumerate(row):
            strings.append(text)
            parts.append(f'<c r="{chr(65 + c)}{r}" t="s"><v>{len(strings) - 1}</v></c>')
        cells.append(f'<row r="{r}">{"".join(parts)}</row>')
    ns = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'
    shared = f"<sst {ns}>" + "".join(f"<si><t>{s}</t></si>" for s in strings) + "</sst>"
    sheet = f'<worksheet {ns}><sheetData>{"".join(cells)}</sheetData></worksheet>'
    return make_zip([("xl/sharedStrings.xml", shared), ("xl/worksheets/sheet1.xml", sheet)])


class ArchiveAndXlsxTests(unittest.TestCase):
    def test_archive_utf8_names_without_flag(self):
        raw = make_zip([("Dxxnem4Ekler/x.pdf", b"%PDF"), ("ABC_123_2025_4.xls", b"<html/>")])
        raw = raw.replace(b"Dxxnem", "Dönem".encode("utf-8"))
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            self.assertFalse(any(i.flag_bits & 0x800 for i in z.infolist()))
            self.assertEqual(parse.zip_name(z.infolist()[0]), "Dönem4Ekler/x.pdf")
        self.assertEqual(list(parse.iter_statement_archive(io.BytesIO(raw))),
                         [("ABC", 123, 2025, 4, b"<html/>")])

    def test_parse_item_export(self):
        header = ["Şirket", "Bildirim ID", "Gönderim", "Yıl", "Dönem", "Nitelik", "Para", "Düzen",
                  "Toplam Varlıklar", "Net Kâr"]
        data = ["ABC A.Ş.", "123", "04.12.2026 23:27:01", "2025", "4", "Konsolide", "1.000 TL", "Cari",
                "1.234", "(5,5)"]
        book = xlsx([["Rapor"], ["Başlık"], header, data, ["", ""]])
        records = parse.parse_item_export(book, {"Toplam Varlıklar": "ifrs-full_Assets"})
        self.assertEqual(len(records), 2)
        first = records[0]
        self.assertEqual((first["disclosure_index"], first["year"], first["period"]), (123, 2025, 4))
        self.assertEqual((first["currency"], first["scale"]), ("TL", 1000))
        self.assertEqual(first["publish_time"], "2026-12-04 23:27:01")
        self.assertEqual((first["item_id"], first["value"]), ("ifrs-full_Assets", 1234.0))
        self.assertEqual((records[1]["item_id"], records[1]["value"]), (None, -5.5))
        self.assertEqual(parse.parse_item_export(xlsx([["a", "b", "c"]])), [])

    def test_xlsx_with_doctype_is_rejected(self):
        evil = make_zip([("xl/sharedStrings.xml", '<!DOCTYPE x [<!ENTITY a "b">]><sst/>'),
                         ("xl/worksheets/sheet1.xml", "<worksheet/>")])
        with self.assertRaises(ValueError):
            parse.read_xlsx_rows(evil)
        with self.assertRaises(ValueError):
            parse._safe_xml(b"<!doctype x><a/>")


class FakeResponse:
    def __init__(self, body, content_type="application/json"):
        self.body = body
        self.headers = email.message.Message()
        self.headers["Content-Type"] = content_type

    def read(self):
        return self.body

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def http_error(code):
    return HTTPError("http://x", code, "err", email.message.Message(), io.BytesIO(b""))


class ClientTests(unittest.TestCase):
    def client(self, outcomes, **kw):
        calls, sleeps = [], []

        def opener(request, timeout=None):
            calls.append(request)
            outcome = outcomes.pop(0)
            if isinstance(outcome, BaseException):
                raise outcome
            return outcome

        return KapClient(min_interval=0, opener=opener, sleep=sleeps.append, **kw), calls, sleeps

    def test_json_success_and_post_payload(self):
        c, calls, _ = self.client([FakeResponse(b'{"a": 1}')])
        self.assertEqual(c.get_json("api/x", {"k": "v"}), {"a": 1})
        self.assertEqual(calls[0].full_url, "https://www.kap.org.tr/tr/api/x")
        self.assertEqual(json.loads(calls[0].data), {"k": "v"})
        self.assertEqual(c.requests, 1)

    def test_retry_on_503_then_success(self):
        c, calls, sleeps = self.client([http_error(503), URLError("down"), FakeResponse(b"[]")])
        self.assertEqual(c.get_json("api/x"), [])
        self.assertEqual(len(calls), 3)
        self.assertEqual(sleeps, [2, 4])

    def test_no_retry_on_500(self):
        c, calls, _ = self.client([http_error(500), FakeResponse(b"[]")])
        with self.assertRaises(KapError) as ctx:
            c.get_json("api/x")
        self.assertEqual(ctx.exception.status, 500)
        self.assertEqual(len(calls), 1)

    def test_retries_exhausted(self):
        c, calls, _ = self.client([http_error(503)] * 4, retries=3)
        with self.assertRaises(KapError) as ctx:
            c.get_json("api/x")
        self.assertEqual(ctx.exception.status, 503)
        self.assertEqual(len(calls), 4)

    def test_non_json_content_type_and_bad_json(self):
        c, _, _ = self.client([FakeResponse(b"<html/>", "text/html"),
                               FakeResponse(b"{oops", "application/json")])
        with self.assertRaises(KapError):
            c.get_json("api/x")
        with self.assertRaises(KapError):
            c.get_json("api/x")

    def test_bad_lang(self):
        with self.assertRaises(ValueError):
            KapClient(lang="de")

    def test_unwrap_java_bytes(self):
        pdf = b"%PDF-1.7\n"
        header = bytes.fromhex("aced0005757200025b42acf317f8060854e00200007870")
        self.assertEqual(unwrap_java_bytes(header + len(pdf).to_bytes(4, "big") + pdf), pdf)
        self.assertEqual(unwrap_java_bytes(pdf), pdf)
        with self.assertRaises(KapError):
            unwrap_java_bytes(header + (99).to_bytes(4, "big") + pdf)
        with self.assertRaises(KapError):
            unwrap_java_bytes(bytes.fromhex("aced0005") + b"zz")


class RecordingClient:
    """Fake client routed by exact path; records (path, payload)."""
    lang = "tr"

    def __init__(self, routes=None):
        self.routes = routes or {}
        self.calls = []
        self.requests = 0

    def get_json(self, path, payload=None):
        self.calls.append((path, payload))
        self.requests += 1
        result = self.routes.get(path, [])
        if isinstance(result, BaseException):
            raise result
        return result

    def get_bytes(self, path, payload=None, accept="*/*"):
        self.calls.append((path, payload))
        self.requests += 1
        return "application/zip", self.routes.get(path, b"")

    def get_text(self, path):
        self.calls.append((path, None))
        self.requests += 1
        return self.routes.get(path, "")

    def download(self, path, destination, payload=None):
        self.calls.append((path, destination))
        self.requests += 1
        with open(destination, "wb") as f:
            f.write(self.routes[path])
        return len(self.routes[path])


GROUP_XLSX = xlsx([["Endeksler Listesi"], ["BIST 30"], ["Sıra", "Kod", "Şirket Unvanı"],
                   ["1", "ABC", "ABC A.Ş."], ["2", "DEF", "DEF A.Ş."], ["BIST BOŞ"],
                   ["Sıra", "Kod", "Şirket Unvanı"], ["Kayıt Bulunamadı"]])


class ApiTests(unittest.TestCase):
    def test_range_over_91_days_rejected(self):
        client = RecordingClient()
        with self.assertRaises(KapError):
            api.disclosure_list(client, date(2026, 1, 1), date(2026, 4, 2))  # 92 days
        self.assertEqual(client.calls, [])
        api.disclosure_list(client, date(2026, 1, 1), date(2026, 4, 1))      # 91 days
        self.assertEqual(client.calls[0][1]["fromDate"], "01.01.2026")

    def test_range_splits_into_windows(self):
        client = RecordingClient()
        list(api.disclosure_list_range(client, date(2026, 1, 1), date(2026, 7, 1)))
        windows = [(p["fromDate"], p["toDate"]) for _, p in client.calls]
        self.assertEqual(windows, [("01.01.2026", "01.04.2026"), ("02.04.2026", "01.07.2026")])
        for _, payload in client.calls:
            self.assertEqual(payload["memberTypes"], ["IGS", "DDK"])

    def test_disclosure_detail_empty_raises(self):
        with self.assertRaises(KapError):
            api.disclosure_detail(RecordingClient(), 5)


def disclosure(index, **basic):
    basic.update(disclosureIndex=index)
    basic.setdefault("publishDate", "04.12.2026 23:27:01")
    return {"disclosureBasic": basic}


class StoreTests(unittest.TestCase):
    def setUp(self):
        self.store = Store(":memory:")
        self.addCleanup(self.store.close)

    def test_upsert_disclosures_idempotent(self):
        rows = [disclosure(1, stockCode="ABC", title="T1", mkkMemberOid="m1"),
                disclosure(2, stockCode="XYZ"), {"disclosureBasic": {}}]
        self.assertEqual(self.store.upsert_disclosures(rows), 2)
        self.store.upsert_disclosures(rows)
        self.assertEqual(self.store.counts()["disclosures"], 2)
        row = self.store.query("SELECT * FROM disclosures WHERE disclosure_index = 1")[0]
        self.assertEqual((row["publish_time"], row["stock_code"]), ("2026-12-04 23:27:01", "ABC"))

    def test_store_detail(self):
        detail = {"disclosure": disclosure(7, title="Genel Kurul", summary="Davet"),
                  "disclosureBody": ["<p>Olağan toplantı</p>", None],
                  "attachments": [{"objId": "o1", "fileName": "a.pdf", "fileExtension": "pdf"}]}
        self.assertEqual(self.store.store_detail(detail), 7)
        self.store.store_detail(detail)
        self.assertEqual(self.store.query("SELECT text FROM disclosure_bodies")[0]["text"],
                         "Olağan toplantı")
        self.assertEqual(self.store.query("SELECT file_name FROM attachments"),
                         [{"file_name": "a.pdf"}])
        self.assertIsNotNone(self.store.query("SELECT detail_loaded_at FROM disclosures")[0]
                             ["detail_loaded_at"])
        if self.store.has_fts:
            hits = self.store.query(
                "SELECT rowid FROM disclosure_search WHERE disclosure_search MATCH ?", ("toplantı",))
            self.assertEqual(hits, [{"rowid": 7}])

    def test_store_statement_and_view(self):
        parsed = parse.parse_statement(SINGLE)
        self.assertEqual(self.store.store_statement(9, "ABC", 2026, 1, parsed, "test"), 2)
        self.store.store_statement(9, "ABC", 2026, 1, parsed, "test")  # replaced, not duplicated
        self.assertEqual(self.store.counts()["statements"], 1)
        rows = self.store.query("SELECT column_label, is_current, value FROM v_statement_lines "
                                "WHERE label LIKE 'Nakit%' ORDER BY column_label")
        self.assertEqual([(r["is_current"], r["value"]) for r in rows],
                         [(1, 29086476.0), (0, -1234.0)])
        self.assertTrue(self.store.has_statement(9))

    def test_upsert_expected_company_and_fund(self):
        company = {"kapTitle": "ABC A.Ş.", "stockCode": "ABC", "subject": "Finansal Rapor",
                   "ruleTypeTerm": "Yıllık", "year": 2026, "startDate": "2026-12-01",
                   "endDate": "2026-12-31", "ruleOid": "r1"}
        fund = {"fundName": "Fon A", "fundCode": "FNA", "subject": "Rapor", "ruleType": "Aylık",
                "startDate": "2026-12-01"}
        self.assertEqual(self.store.upsert_expected([company], "company"), 1)
        self.assertEqual(self.store.upsert_expected([fund], "fund"), 1)
        self.store.upsert_expected([company], "company")
        rows = self.store.query("SELECT * FROM expected_filings ORDER BY scope")
        self.assertEqual([(r["scope"], r["title"], r["code"], r["rule_type"]) for r in rows],
                         [("company", "ABC A.Ş.", "ABC", "Yıllık"), ("fund", "Fon A", "FNA", "Aylık")])
        self.assertEqual(rows[0]["rule_oid"], "r1")

    def test_upsert_ca(self):
        days = [{"date": "2026/12/02",
                 "generalMeeting": {"companies": ["A", "B"], "disclosureIndex": [10, 11], "count": 2},
                 "dividendPayment": {"companies": ["A"], "disclosureIndex": [12], "count": 1},
                 "tenderOffer": None}]
        self.assertEqual(self.store.upsert_ca(days), 3)
        self.store.upsert_ca(days)
        rows = self.store.query("SELECT * FROM ca_events ORDER BY disclosure_index")
        self.assertEqual(len(rows), 3)
        self.assertEqual((rows[0]["event_date"], rows[0]["event_type"], rows[1]["company_title"]),
                         ("2026-12-02", "generalMeeting", "B"))

    def test_state(self):
        self.store.set_state("k", 1)
        self.store.set_state("k", 2)
        self.assertEqual(self.store.get_state("k"), "2")
        self.assertEqual(self.store.get_state("none", "d"), "d")


class PipelineTests(unittest.TestCase):
    def setUp(self):
        self.store = Store(":memory:")
        self.addCleanup(self.store.close)
        self.log = []

    def pipeline(self, client, today):
        return Pipeline(self.store, client, log=self.log.append, today=today)

    def test_disclosures_watermark_and_overlap(self):
        client = RecordingClient({"api/disclosure/list/main": [disclosure(1, stockCode="ABC")]})
        self.assertEqual(self.pipeline(client, date(2026, 12, 5)).disclosures(funds=False), 1)
        payload = client.calls[0][1]
        self.assertEqual((payload["fromDate"], payload["toDate"]), ("06.11.2026", "05.12.2026"))
        self.assertEqual(self.store.get_state("disclosures.companies.until"), "2026-12-05")
        client.calls.clear()
        self.pipeline(client, date(2026, 12, 10)).disclosures(funds=False)
        self.assertEqual(client.calls[0][1]["fromDate"], f"{5 - OVERLAP_DAYS:02d}.12.2026")
        self.assertEqual(client.calls[0][1]["toDate"], "10.12.2026")
        self.assertEqual(self.store.get_state("disclosures.companies.until"), "2026-12-10")
        self.assertEqual(self.store.counts()["disclosures"], 1)
        self.assertEqual(self.store.query("SELECT status FROM etl_runs")[0]["status"], "ok")

    def test_details_marks_500_unavailable(self):
        self.store.upsert_disclosures([disclosure(1), disclosure(2)])
        good = [{"disclosure": disclosure(1), "disclosureBody": ["<p>x</p>"], "attachments": []}]
        client = RecordingClient({"api/notification/attachment-detail/1": good,
                                  "api/notification/attachment-detail/2": KapError("boom", 500)})
        self.assertEqual(self.pipeline(client, date(2026, 12, 5)).details(), 1)
        marks = {r["disclosure_index"]: r["detail_loaded_at"] for r in self.store.query(
            "SELECT disclosure_index, detail_loaded_at FROM disclosures")}
        self.assertEqual(marks[2], "unavailable")
        self.assertNotIn(marks[1], (None, "unavailable"))

    def test_details_other_errors_propagate_and_are_recorded(self):
        self.store.upsert_disclosures([disclosure(1)])
        client = RecordingClient({"api/notification/attachment-detail/1": KapError("down", 503)})
        with self.assertRaises(KapError):
            self.pipeline(client, date(2026, 12, 5)).details()
        self.assertEqual(self.store.query("SELECT status FROM etl_runs")[0]["status"], "failed")

    def test_reference(self):
        routes = {"api/company/items/IGS/A": [{"mkkMemberOid": "m1", "stockCode": "ABC",
                                               "kapMemberTitle": "ABC A.Ş."}],
                  "api/fund/founder/BYF": [{"mkkMemberOid": "f1", "title": "Kurucu"}],
                  "api/fund/criteria/BYF/Y": [{"fundOid": "fo1", "fundCode": "FNA",
                                               "mkkMemberOid": "f1"}],
                  "api/disclosure/subjects/ALL/Y": [{"subjectOid": "s1", "subject": "Konu"}],
                  "api/disclosure/subjects/ALL/N": [{"subjectOid": "s2", "subject": "Fon konu"}],
                  "api/analysis/compare-items-by-sector/GENERAL": [{"itemId": "i1",
                                                                    "websiteLabel": "Varlık"}],
                  "api/company/indices/excel": GROUP_XLSX}
        total = self.pipeline(RecordingClient(routes), date(2026, 12, 5)).reference(("IGS",), ("BYF",))
        counts = self.store.counts()
        self.assertEqual((counts["companies"], counts["funds"], counts["subjects"],
                          counts["statement_items"]), (1, 1, 2, 1))
        self.assertEqual(total, 7)
        self.assertEqual(self.store.query(
            "SELECT group_name, position, stock_code FROM company_groups ORDER BY stock_code"),
            [{"group_name": "BIST 30", "position": 1, "stock_code": "ABC"},
             {"group_name": "BIST 30", "position": 2, "stock_code": "DEF"}])
        self.assertEqual(self.store.query("SELECT founder_title FROM funds")[0]["founder_title"],
                         "Kurucu")
        self.assertEqual(self.store.get_state("reference.loaded_on"), "2026-12-05")

    def test_failed_job_recorded(self):
        client = RecordingClient({"api/company/items/IGS/A": KapError("nope", 500)})
        with self.assertRaises(KapError):
            self.pipeline(client, date(2026, 12, 5)).reference(("IGS",), ())
        run = self.store.query("SELECT job, status, message FROM etl_runs")[0]
        self.assertEqual((run["job"], run["status"]), ("reference", "failed"))
        self.assertIn("nope", run["message"])


class MainTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.db = os.path.join(self.tmp.name, "kap.sqlite")

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = main(["--db", self.db, *args])
        return code, out.getvalue(), err.getvalue()

    def test_init_and_sql(self):
        code, out, _ = self.run_main("init")
        self.assertEqual(code, 0)
        self.assertIn("ready", out)
        code, out, _ = self.run_main("sql", "SELECT COUNT(*) AS n FROM disclosures")
        self.assertEqual((code, json.loads(out)), (0, [{"n": 0}]))

    def test_sql_refuses_writes(self):
        self.run_main("init")
        code, _, err = self.run_main("sql", "INSERT INTO etl_state(key, value) VALUES ('a', 'b')")
        self.assertEqual(code, 1)
        self.assertIn("error", err)
        _, out, _ = self.run_main("sql", "SELECT COUNT(*) AS n FROM etl_state")
        self.assertEqual(json.loads(out), [{"n": 0}])

    def test_sql_missing_db(self):
        self.assertEqual(self.run_main("sql", "SELECT 1")[0], 1)


def _company(oid, code, title, kap_type="IGS", state="A", traded="1", kap_oid=None):
    return {"mkkMemberOid": oid, "kapMemberOid": kap_oid or oid + code, "stockCode": code,
            "kapMemberTitle": title, "kapMemberType": kap_type, "kapMemberState": state,
            "payIslemDurumu": traded}


class NamesAndListingTests(unittest.TestCase):
    def setUp(self):
        from kapetl import names
        self.names = names
        self.store = Store(":memory:")
        self.store.upsert_companies([
            _company("a1", "ASELS", "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş."),
            _company("k1", "KCHOL", "KOÇ HOLDİNG A.Ş."),
            _company("k2", "KOCFN", "KOÇ FİNANSMAN A.Ş.", traded="0"),
            _company("i1", "ISATR, ISCTR", "TÜRKİYE İŞ BANKASI A.Ş.")], "IGS", "A")
        # an old unlisted membership of the same company must not replace the listed one
        self.store.upsert_companies([_company("a1", "ASELS", "ASELSAN ELEKTRONİK SANAYİ VE TİCARET A.Ş.",
                                              "IGMS", "P", "0", kap_oid="old")], "DK", "P")
        self.store.replace_groups("indices", [("BIST 30", 1, "ASELS", "x"), ("BIST 30", 2, "KCHOL", "y")])
        self.store.replace_sector_tree([("İMALAT", None), ("İMALAT", "SAVUNMA")])
        self.store.replace_groups("sectors", [("SAVUNMA", 1, "ASELS", "x")])
        self.store.upsert_statement_items([{"itemId": "ifrs-full_Assets", "websiteLabel": "Toplam Varlıklar"},
                                           {"itemId": "ifrs-full_Revenue", "websiteLabel": "Hasılat"}],
                                          "GENERAL")

    def test_company_by_code_name_and_folding(self):
        for term in ("ASELS", "aselsan", "Aselsan Elektronik", "ISCTR", "türkiye iş bankası",
                     "turkiye is bankasi"):
            self.assertIn(self.names.company(self.store, term)["mkk_member_oid"], ("a1", "i1"))
        self.assertEqual(self.names.company(self.store, "koç holding")["stock_code"], "KCHOL")

    def test_ambiguous_and_unknown(self):
        with self.assertRaisesRegex(KapError, "KCHOL"):
            self.names.company(self.store, "koç")
        with self.assertRaisesRegex(KapError, "No company"):
            self.names.company(self.store, "yok böyle")

    def test_periods_years_classes_items(self):
        n = self.names
        self.assertEqual(n.periods("yıllık"), [4])
        self.assertEqual(n.periods("6 aylık, yıllık"), [2, 4])
        self.assertEqual(n.periods("q1-q3"), [1, 2, 3])
        self.assertEqual(n.periods("tümü"), [1, 2, 3, 4])
        self.assertEqual(n.years("son 3", date(2026, 12, 5)), [2024, 2025, 2026])
        self.assertEqual(n.years("2021-2023"), [2021, 2022, 2023])
        self.assertEqual(n.disclosure_class("özel durum"), "ODA")
        self.assertEqual(n.items(self.store, ["toplam varlıklar", "Hasılat", "ifrs-full_Assets"]),
                         ["ifrs-full_Assets", "ifrs-full_Revenue", "ifrs-full_Assets"])
        with self.assertRaises(KapError):
            n.periods("on aylık")

    def test_groups_and_listing(self):
        group, members = self.names.group_members(self.store, "indices", "bist30")
        self.assertEqual((group, [m["stock_code"] for m in members]), ("BIST 30", ["ASELS", "KCHOL"]))
        rows = {r["stock_code"]: r for r in self.store.query("SELECT * FROM v_companies")}
        self.assertEqual(rows["ASELS"]["listing"], "traded")
        self.assertEqual(rows["KOCFN"]["listing"], "not_traded")
        self.assertEqual((rows["ASELS"]["main_sectors"], rows["ASELS"]["sub_sectors"]),
                         ("İMALAT", "SAVUNMA"))
        self.assertEqual(self.store.query("SELECT COUNT(*) n FROM memberships")[0]["n"], 5)

    def test_find(self):
        found = self.names.search_all(self.store, "aselsan")
        self.assertEqual(found[0]["code"], "ASELS")


class SectorTreeTests(unittest.TestCase):
    def test_escaped_rsc_payload(self):
        page = ('<script>self.__next_f.push([1,"22:[{\\"sectorTitles\\":[{\\"mainSector\\":'
                '\\"DİĞER\\",\\"normalSector\\":null},{\\"mainSector\\":\\"İMALAT\\",'
                '\\"normalSector\\":[\\"GIDA\\",\\"SAVUNMA\\"]}]}]"])</script>')
        self.assertEqual(parse.parse_sector_tree(page),
                         [("DİĞER", None), ("İMALAT", None), ("İMALAT", "GIDA"), ("İMALAT", "SAVUNMA")])
        self.assertEqual(parse.parse_sector_tree("<html></html>"), [])


class WafTests(unittest.TestCase):
    def test_html_instead_of_json_is_flagged(self):
        response = FakeResponse(b"<html>blocked</html>", "text/html")
        client = KapClient(opener=lambda request, timeout: response, sleep=lambda s: None,
                           min_interval=0)
        with self.assertRaises(KapError) as caught:
            client.get_json("api/x")
        self.assertTrue(caught.exception.blocked)


if __name__ == "__main__":
    unittest.main()
