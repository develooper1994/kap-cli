import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest.mock import patch

from kap import KapError, attachment_bytes, disclosure_detail, download_attachment, list_disclosures


PDF = b"%PDF-1.7\n%%EOF\n"
JAVA_HEADER = bytes.fromhex("aced0005757200025b42acf317f8060854e00200007870")
WRAPPED_PDF = JAVA_HEADER + len(PDF).to_bytes(4, "big") + PDF
ATTACHMENT_OID = "4028328c9d7b22d3019df3275497107c"


class DisclosureTests(unittest.TestCase):
    def test_list_converts_iso_dates_and_uses_disclosure_index_for_url(self):
        member = "4028e4a1413b7ef401413bc2251e0047"
        sample = {"disclosureBasic": {"disclosureIndex": 1600707, "disclosureId": "other-id"}}
        with patch("kap.fetch_rows", return_value=[sample]) as request:
            result = list_disclosures(member, date(2026, 4, 26), date(2026, 5, 11))
        path, payload = request.call_args.args
        self.assertEqual(path, "/api/disclosure/list/main")
        self.assertEqual(payload["fromDate"], "26.04.2026")
        self.assertEqual(payload["toDate"], "11.05.2026")
        self.assertEqual(payload["mkkMemberOid"], member)
        self.assertEqual(result[0]["url"], "https://www.kap.org.tr/tr/Bildirim/1600707")

    def test_no_attachments_and_optional_body(self):
        sample = {"disclosure": {"disclosureBasic": {"disclosureIndex": 1599128}},
                  "disclosureBody": ["<p>Example</p>"], "attachments": []}
        with patch("kap.fetch_rows", return_value=[sample]):
            short = disclosure_detail(1599128, False)
            full = disclosure_detail(1599128, True)
        self.assertEqual(short["attachments"], [])
        self.assertNotIn("disclosureBody", short)
        self.assertEqual(full["disclosureBody"], sample["disclosureBody"])


class AttachmentTests(unittest.TestCase):
    def test_extracts_pdf_from_a_primitive_byte_array(self):
        self.assertEqual(attachment_bytes("application/pdf", WRAPPED_PDF), PDF)

    def test_preserves_unwrapped_binary(self):
        self.assertEqual(attachment_bytes("application/pdf", PDF), PDF)
        archive = b"PK\x03\x04data"
        self.assertEqual(attachment_bytes("application/zip", archive), archive)

    def test_rejects_invalid_responses(self):
        cases = [
            ("application/pdf", b"\xac\xed\x00\x05sr\x00\x01", "unsupported"),
            ("application/pdf", JAVA_HEADER, "unsupported"),
            ("application/pdf", WRAPPED_PDF[:-1], "length"),
            ("application/pdf", WRAPPED_PDF + b"x", "length"),
            ("application/pdf", b"not a PDF", "invalid attachment"),
            ("text/html", b"<html>Try again</html>", "instead of an attachment"),
        ]
        for content_type, content, message in cases:
            with self.subTest(content_type=content_type, message=message):
                with self.assertRaisesRegex(KapError, message):
                    attachment_bytes(content_type, content)

    def test_leaves_invalid_and_existing_output_paths_alone(self):
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder) / "attachment.pdf"
            with patch("kap.fetch_response", return_value=("application/pdf", WRAPPED_PDF[:-1])):
                with self.assertRaisesRegex(KapError, "length"):
                    download_attachment(ATTACHMENT_OID, output)
            self.assertFalse(output.exists())

            with patch("kap.fetch_response", return_value=("application/pdf", WRAPPED_PDF)):
                result = download_attachment(ATTACHMENT_OID, output)
                self.assertEqual(result["bytes"], len(PDF))
                self.assertEqual(output.read_bytes(), PDF)
                with self.assertRaisesRegex(KapError, "Could not write"):
                    download_attachment(ATTACHMENT_OID, output)
                self.assertEqual(output.read_bytes(), PDF)


if __name__ == "__main__":
    unittest.main()
