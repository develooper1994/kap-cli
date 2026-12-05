import io
import unittest
import zipfile
import zlib
from unittest import mock

from kapetl import documents as docs


def build_pdf(content_stream=None, flate=False, image=False, font=True):
    """Minimal valid one-page PDF with xref table."""
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>"]
    resources = b"/Font << /F1 5 0 R >>" if font else b""
    if image:
        resources += b" /XObject << /Im0 6 0 R >>"
    objects.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << "
                   + resources + b" >> /Contents 4 0 R >>")
    stream, extra = content_stream or b"", b""
    if flate:
        stream, extra = zlib.compress(stream), b" /Filter /FlateDecode"
    objects.append(b"<< /Length %d%s >>\nstream\n" % (len(stream), extra) + stream + b"\nendstream")
    objects.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>" if font else b"null")
    objects.append(b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray "
                   b"/BitsPerComponent 8 /Length 1 >>\nstream\n\x00\nendstream" if image else b"null")
    out, offsets = bytearray(b"%PDF-1.4\n"), []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


TEXT_STREAM = (b"BT /F1 12 Tf 72 700 Td (Hello \\(KAP\\) world) Tj 0 -14 Td "
               b"[(Kar) -300 (Pay\\375) 20 <00440061>] TJ ET")
TURKISH_STREAM = (b"BT /F1 12 Tf 72 700 Td (K\\342r Pay\\375 Da\\360\\375t\\375m) Tj ET")
SCANNED = build_pdf(image=True, font=False)


def xlsx_bytes():
    sheet = (b'<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>'
             b'<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c></row></sheetData></worksheet>')
    shared = (b'<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
              b'<si><t>Toplam Varl\xc4\xb1klar</t></si></sst>')
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("[Content_Types].xml", "<Types/>")
        z.writestr("xl/workbook.xml", "<workbook/>")
        z.writestr("xl/sharedStrings.xml", shared)
        z.writestr("xl/worksheets/sheet1.xml", sheet)
    return buf.getvalue()


def docx_bytes():
    body = ('<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>'
            '<w:p><w:r><w:t>Sorumluluk</w:t></w:r></w:p><w:p><w:r><w:t>Beyanı</w:t></w:r></w:p>'
            '</w:body></w:document>').encode()
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("[Content_Types].xml", "<Types/>")
        z.writestr("word/document.xml", body)
    return buf.getvalue()


class SniffTests(unittest.TestCase):
    def test_magic_bytes(self):
        cases = [(b"%PDF-1.7\n", "pdf"), (b"\x89PNG\r\n\x1a\nxxxx", "png"), (b"\xff\xd8\xff\xe0xx", "jpeg"),
                 (b"II*\x00abcd", "tiff"), (b"MM\x00*abcd", "tiff"), (b"GIF89a....", "gif"),
                 (b"RIFF\x00\x00\x00\x00WEBPVP8 ", "webp"),
                 (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + b"\x00" * 20, "ole")]
        for data, kind in cases:
            self.assertEqual(docs.sniff(data)["kind"], kind)
        self.assertEqual(docs.sniff(b"%PDF-1.4")["mime"], "application/pdf")

    def test_ooxml_and_zip(self):
        self.assertEqual(docs.sniff(xlsx_bytes())["kind"], "xlsx")
        self.assertEqual(docs.sniff(docx_bytes())["kind"], "docx")
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as z:
            z.writestr("a.txt", "x")
        self.assertEqual(docs.sniff(buf.getvalue(), "x.zip")["kind"], "zip")

    def test_html_text_extension_other(self):
        self.assertEqual(docs.sniff(b"<html><body><table></table>", "a.xls")["kind"], "html")
        self.assertEqual(docs.sniff(b"hello", "a.txt")["kind"], "text")
        self.assertEqual(docs.sniff(b"\x00\x01\x02\x03", "a.xls")["kind"], "ole")
        self.assertEqual(docs.sniff(b"\x00\x01\x02\x03")["kind"], "other")
        self.assertEqual(docs.sniff(b"")["kind"], "other")
        self.assertEqual(docs.sniff(None)["kind"], "other")


class PdfTests(unittest.TestCase):
    def test_info_plain_text(self):
        info = docs.pdf_info(build_pdf(TEXT_STREAM))
        self.assertEqual((info["pages"], info["has_text"], info["scanned"], info["images"]), (1, True, False, 0))
        self.assertFalse(info["encrypted"])

    def test_info_flate_without_font_resource(self):
        info = docs.pdf_info(build_pdf(TEXT_STREAM, flate=True, font=False))
        self.assertTrue(info["has_text"])

    def test_info_scanned(self):
        info = docs.pdf_info(SCANNED)
        self.assertEqual((info["pages"], info["has_text"], info["scanned"], info["images"]), (1, False, True, 1))

    def test_info_encrypted_flag(self):
        self.assertTrue(docs.pdf_info(SCANNED + b"\ntrailer << /Encrypt 9 0 R >>")["encrypted"])

    def test_garbage_and_truncated(self):
        for data in (b"", None, b"%PDF-1.4\n1 0 obj\n<< /Type /Page", b"%PDF-1.4 \x00\xff" * 50,
                     build_pdf(TEXT_STREAM)[:150]):
            info = docs.pdf_info(data)
            self.assertIn("pages", info)
            self.assertEqual(docs.pdf_text(data)[1] in ("none", "stdlib"), True)

    def test_text_stdlib(self):
        text, method = docs.pdf_text(build_pdf(TEXT_STREAM), use_pypdf=False)
        self.assertEqual(method, "stdlib")
        self.assertIn("Hello (KAP) world", text)
        self.assertIn("Da", text)

    def test_text_flate_and_turkish(self):
        text, method = docs.pdf_text(build_pdf(TURKISH_STREAM, flate=True), use_pypdf=False)
        self.assertEqual((text, method), ("Kâr Payı Dağıtım", "stdlib"))

    def test_text_tj_spacing_and_hex(self):
        text, _ = docs.pdf_text(build_pdf(TEXT_STREAM), use_pypdf=False)
        # -300 kerning becomes a space; hex string 0044 0061 decodes to "Da"
        self.assertEqual(text.splitlines()[-1], "Kar PayıDa")

    def test_text_none_for_scanned(self):
        self.assertEqual(docs.pdf_text(SCANNED, use_pypdf=False), ("", "none"))

    def test_text_forced_fallback_with_pypdf_present(self):
        fake = mock.Mock()
        fake.PdfReader.side_effect = RuntimeError("boom")
        with mock.patch.object(docs, "pypdf", fake):
            text, method = docs.pdf_text(build_pdf(TEXT_STREAM))
        self.assertEqual(method, "stdlib")
        self.assertIn("Hello", text)

    def test_decompression_bomb_is_capped(self):
        bomb = zlib.compress(b"A" * 5_000_000)
        with mock.patch.object(docs, "MAX_STREAM", 10_000):
            self.assertEqual(len(docs._inflate(bomb, docs.MAX_STREAM)), 10_000)
            pdf = build_pdf(b"BT (x) Tj ET" + b" " * 5_000_000, flate=True)
            self.assertTrue(docs.pdf_info(pdf)["pages"] >= 1)
            docs.pdf_text(pdf, use_pypdf=False)  # must not raise
        with mock.patch.object(docs, "MAX_TOTAL", 100):
            self.assertEqual(docs._inflate(bomb, 0), b"")

    def test_damaged_flate_keeps_prefix(self):
        data = zlib.compress(b"BT (abc) Tj ET " * 200)
        self.assertTrue(docs._inflate(data[:len(data) // 2], 1000).startswith(b"BT (abc)"))


class OcrTests(unittest.TestCase):
    def test_missing_tool_reports_reason(self):
        with mock.patch.object(docs.shutil, "which", return_value=None):
            self.assertEqual(docs.ocr(b"x", "png"), (None, "tesseract not installed"))
            self.assertEqual(docs.ocr(b"x", "pdf"), (None, "tesseract not installed"))

    def test_missing_pdftoppm(self):
        with mock.patch.object(docs.shutil, "which", lambda n: "/x/tesseract" if n == "tesseract" else None):
            self.assertEqual(docs.ocr(b"x", "pdf"), (None, "pdftoppm not installed"))

    def test_unsupported_kind(self):
        self.assertEqual(docs.ocr(b"x", "xlsx")[0], None)

    @unittest.skipIf(docs.shutil.which("tesseract"), "tesseract is installed")
    def test_not_installed_here(self):
        self.assertEqual(docs.ocr(b"x", "png"), (None, "tesseract not installed"))


class ClassifyTests(unittest.TestCase):
    def test_each_type(self):
        cases = {
            "financial_report": "Finansal Rapor", "activity_report": "Faaliyet Raporu",
            "audit_report": "Bağımsız Denetim Raporu", "responsibility_statement": "Sorumluluk Beyanı",
            "portfolio_distribution": "Portföy Dağılım Raporu", "weekly_report": "Haftalık Rapor",
            "dividend": "Kâr Payı Dağıtım Tablosu", "general_assembly": "Hazır Bulunanlar Listesi",
            "capital_change": "Bedelsiz Sermaye Artırımı", "prospectus": "İzahname",
            "fund_info": "Yatırımcı Bilgi Formu", "governance": "Kurumsal Yönetim Uyum Raporu",
            "sustainability": "Sürdürülebilirlik Raporu", "investor_presentation": "Yatırımcı Sunumu",
            "rating": "Derecelendirme Notu", "material_event": "Özel Durum Açıklaması (Genel)",
            "company_info_form": "Şirket Genel Bilgi Formu",
        }
        for key, title in cases.items():
            self.assertEqual(docs.classify_report(title=title), key, title)
        self.assertEqual({r["key"] for r in docs.REPORT_TYPES}, set(cases))

    def test_variants_and_fields(self):
        self.assertEqual(docs.classify_report(title="KAR PAYI DAĞITIM"), "dividend")
        self.assertEqual(docs.classify_report(title="Temettü"), "dividend")
        self.assertEqual(docs.classify_report(subject="FINANSAL TABLO"), "financial_report")
        self.assertEqual(docs.classify_report(file_name="Denetçi_Raporu.pdf"), "audit_report")
        self.assertEqual(docs.classify_report(file_name="Fon Bilgi Formu.pdf"), "fund_info")
        self.assertEqual(docs.classify_report(title="Toplantı Tutanağı"), "general_assembly")
        self.assertEqual(docs.classify_report(title="Duyuru"), "other")
        self.assertEqual(docs.classify_report(), "other")

    def test_precedence(self):
        self.assertEqual(docs.classify_report(title="Finansal Rapor Sorumluluk Beyanı"),
                         "responsibility_statement")
        self.assertEqual(docs.classify_report(title="Finansal Tablolar ve Bağımsız Denetim Raporu"),
                         "audit_report")
        self.assertEqual(docs.classify_report(title="Genel Kurul Kâr Payı Dağıtım Önerisi"), "dividend")
        self.assertEqual(docs.classify_report(title="Faaliyet Raporu", file_name="Finansal Rapor.pdf"),
                         "activity_report")


class ExtractorTests(unittest.TestCase):
    def test_audit(self):
        r = docs.EXTRACTORS["audit_report"]("Görüşümüze göre ... olumlu görüş bildirmekteyiz. "
                                            "İşletmenin sürekliliği ile ilgili önemli belirsizlik")
        self.assertEqual(r["fields"], {"opinion": "olumlu", "going_concern_note": True})
        self.assertEqual(r["confidence"], "high")
        cases = {"ŞARTLI GÖRÜŞ": "sartli", "Olumsuz görüş": "olumsuz",
                 "Görüş bildirmekten kaçınma": "gorus_bildirmekten_kacinma",
                 "an unqualified opinion": "olumlu", "qualified opinion": "sartli",
                 "adverse opinion": "olumsuz", "disclaimer of opinion": "gorus_bildirmekten_kacinma"}
        for text, opinion in cases.items():
            self.assertEqual(docs.EXTRACTORS["audit_report"](text)["fields"]["opinion"], opinion, text)
        empty = docs.EXTRACTORS["audit_report"]("lorem ipsum")
        self.assertEqual((empty["fields"]["opinion"], empty["fields"]["going_concern_note"], empty["confidence"]),
                         (None, False, "low"))

    def test_dividend(self):
        text = ("Kâr Payı Dağıtım Tablosu\nHisse başına brüt temettü (TL): 1,2500\n"
                "Hisse başına net temettü (TL): 1,0625\nToplam brüt kâr payı tutarı: 1.234.567,89 TL\n"
                "Kâr payı ödeme tarihi: 15.03.2024")
        r = docs.EXTRACTORS["dividend"](text)
        self.assertEqual(r["fields"], {"gross_per_share": 1.25, "net_per_share": 1.0625,
                                       "total_gross": 1234567.89, "payment_date": "2024-03-15"})
        self.assertEqual(r["confidence"], "high")
        r = docs.EXTRACTORS["dividend"]("Brüt: 0,50\nÖdeme Tarihi: 2 Nisan 2025")
        self.assertEqual(r["fields"], {"gross_per_share": 0.5, "payment_date": "2025-04-02"})
        self.assertEqual(r["confidence"], "medium")
        self.assertEqual(docs.EXTRACTORS["dividend"]("nothing here")["confidence"], "low")

    def test_portfolio(self):
        text = ("Portföy Dağılım Raporu\nHisse Senedi 62,35%\nDevlet Tahvili %25,10\n"
                "Mevduat 12,55 %\nToplam: 1.000.000 TL\nTarih 15.03.2024")
        r = docs.EXTRACTORS["portfolio_distribution"](text)
        self.assertEqual(r["fields"]["items"], [{"item": "Hisse Senedi", "percent": 62.35},
                                                {"item": "Devlet Tahvili", "percent": 25.1},
                                                {"item": "Mevduat", "percent": 12.55}])
        self.assertEqual(r["confidence"], "high")
        self.assertEqual(docs.EXTRACTORS["portfolio_distribution"]("x")["fields"], {"items": []})

    def test_general_assembly(self):
        r = docs.EXTRACTORS["general_assembly"]("2023 Yılı Olağan Genel Kurul Toplantısı\n"
                                                "Toplantı Tarihi: 28.03.2024")
        self.assertEqual(r["fields"], {"meeting_date": "2024-03-28", "meeting_type": "olagan"})
        r = docs.EXTRACTORS["general_assembly"]("OLAĞANÜSTÜ GENEL KURUL 5 Mayıs 2024 tarihinde")
        self.assertEqual(r["fields"], {"meeting_date": "2024-05-05", "meeting_type": "olaganustu"})
        self.assertEqual(r["confidence"], "high")
        self.assertEqual(docs.EXTRACTORS["general_assembly"]("yok")["confidence"], "low")

    def test_registry_has_required_keys(self):
        self.assertTrue({"audit_report", "dividend", "portfolio_distribution",
                         "general_assembly"} <= set(docs.EXTRACTORS))


class AnalyseTests(unittest.TestCase):
    def test_scanned_pdf_needs_ocr(self):
        r = docs.analyse(SCANNED, "scan.pdf", title="Finansal Rapor")
        self.assertEqual((r["kind"], r["pages"], r["scanned"], r["needs_ocr"], r["has_text"]),
                         ("pdf", 1, True, True, False))
        self.assertEqual((r["text"], r["text_method"], r["report_type"]), ("", "none", "financial_report"))

    def test_scanned_pdf_with_ocr_reason(self):
        with mock.patch.object(docs.shutil, "which", return_value=None):
            r = docs.analyse(SCANNED, use_ocr=True)
        self.assertTrue(r["needs_ocr"])
        self.assertIn("tesseract not installed", r["errors"])

    def test_text_pdf_with_fields(self):
        stream = (b"BT /F1 12 Tf 72 700 Td (Gorusumuze gore olumlu gorus) Tj 0 -14 Td "
                  b"(Isletmenin surekliligi) Tj ET")
        r = docs.analyse(build_pdf(stream, flate=True), "Denetim.pdf", title="Bağımsız Denetim Raporu")
        self.assertEqual((r["report_type"], r["needs_ocr"], r["has_text"]), ("audit_report", False, True))
        self.assertEqual(r["fields"], {"opinion": "olumlu", "going_concern_note": True})
        self.assertEqual(r["confidence"], "high")

    def test_max_chars(self):
        r = docs.analyse(build_pdf(TEXT_STREAM), max_chars=5)
        self.assertEqual(len(r["text"]), 5)

    def test_xlsx_docx_html_text_images(self):
        self.assertIn("Toplam Varlıklar 42", docs.analyse(xlsx_bytes())["text"])
        r = docs.analyse(docx_bytes(), "x.docx")
        self.assertEqual((r["kind"], r["text"], r["report_type"]), ("docx", "Sorumluluk\nBeyanı", "other"))
        html = "<html><table><tr><td>Hisse</td><td>%60</td></tr><tr><td>Tahvil</td><td>%40</td></tr></table>"
        r = docs.analyse(html.encode("cp1254"), "a.xls", title="Portföy Dağılım Raporu")
        self.assertEqual((r["kind"], r["text"]), ("html", "Hisse %60\nTahvil %40"))
        self.assertEqual([i["percent"] for i in r["fields"]["items"]], [60.0, 40.0])
        r = docs.analyse(b"\x89PNG\r\n\x1a\n" + b"\x00" * 20)
        self.assertEqual((r["kind"], r["needs_ocr"]), ("png", True))

    def test_never_raises(self):
        for data in (None, b"", b"%PDF-1.4 garbage", b"PK\x03\x04broken", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
                     b"\xff\xd8\xff", bytes(range(256)) * 4):
            r = docs.analyse(data, "weird.bin", title=None)
            self.assertIn("errors", r)
        broken_xlsx = docs.analyse(b"PK\x03\x04broken", "a.xlsx")
        self.assertEqual(broken_xlsx["text"], "")

    def test_dtd_rejected(self):
        evil = io.BytesIO()
        with zipfile.ZipFile(evil, "w") as z:
            z.writestr("word/document.xml", '<!DOCTYPE x [<!ENTITY a "b">]><x>&a;</x>')
        r = docs.analyse(evil.getvalue(), "a.docx")
        self.assertEqual(r["kind"], "docx")
        self.assertTrue(r["errors"])


if __name__ == "__main__":
    unittest.main()
