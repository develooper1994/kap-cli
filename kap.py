"""Query company disclosures on the public KAP website."""

import argparse
import json
import re
import sys
from datetime import date
from http.client import HTTPException
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import quote
from urllib.request import Request, urlopen


KAP = "https://www.kap.org.tr/tr"
JAVA_STREAM_MAGIC = bytes.fromhex("ac ed 00 05")
JAVA_BYTE_ARRAY_HEADER = bytes.fromhex(
    "ac ed 00 05 75 72 00 02 5b 42 ac f3 17 f8 06 08 54 e0 02 00 00 78 70"
)


class KapError(Exception):
    """A KAP request or response could not be used."""


def fetch_response(path, accept, payload=None):
    headers = {"Accept": accept, "User-Agent": "kap-cli/0.1"}
    body = None
    if payload is not None:
        body = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    request = Request(KAP + path, data=body, headers=headers)
    try:
        with urlopen(request, timeout=15) as response:
            return response.headers.get_content_type(), response.read()
    except HTTPError as error:
        raise KapError(f"KAP returned HTTP {error.code}.") from error
    except (OSError, HTTPException) as error:
        raise KapError(f"Could not read the KAP response: {error}") from error


def fetch_rows(path, payload=None):
    content_type, content = fetch_response(path, "application/json", payload)
    if content_type != "application/json":
        raise KapError("KAP returned an unexpected response type (expected JSON).")
    try:
        rows = json.loads(content)
    except ValueError as error:
        raise KapError("KAP returned invalid JSON.") from error
    if not isinstance(rows, list) or any(not isinstance(row, dict) for row in rows):
        raise KapError("KAP returned an unexpected JSON structure.")
    return rows


def disclosure_summary(basic):
    index = basic["disclosureIndex"]
    return {
        "disclosureIndex": index,
        "stockCode": basic.get("stockCode"),
        "companyTitle": basic.get("companyTitle"),
        "publishDate": basic.get("publishDate"),
        "title": basic.get("title"),
        "summary": basic.get("summary"),
        "attachmentCount": basic.get("attachmentCount"),
        "url": f"{KAP}/Bildirim/{index}",
    }


def list_disclosures(member_oid, start, end):
    rows = fetch_rows(
        "/api/disclosure/list/main",
        {
            "fromDate": start.strftime("%d.%m.%Y"),
            "toDate": end.strftime("%d.%m.%Y"),
            "disclosureTypes": ["ODA", "FR", "DUY", "DG", "CA"],
            "memberTypes": ["IGS", "DDK", "YK", "PYS", "KVH", "DG"],
            "mkkMemberOid": member_oid,
        },
    )
    return [disclosure_summary(row["disclosureBasic"]) for row in rows]


def disclosure_detail(index, include_body):
    rows = fetch_rows(f"/api/notification/attachment-detail/{index}")
    if not rows:
        raise KapError(f"Disclosure {index} was not found.")

    row = rows[0]
    result = disclosure_summary(row["disclosure"]["disclosureBasic"])
    result["attachments"] = [
        {
            "objId": attachment["objId"],
            "fileName": attachment["fileName"],
            "url": f"{KAP}/api/file/download/{quote(attachment['objId'], safe='')}",
        }
        for attachment in row.get("attachments") or []
    ]
    if include_body:
        result["disclosureBody"] = row.get("disclosureBody") or []
    return result


def attachment_bytes(content_type, content):
    if content_type in {"text/html", "application/xhtml+xml", "application/json"}:
        raise KapError(f"KAP returned {content_type} instead of an attachment.")

    if content.startswith(JAVA_STREAM_MAGIC):
        # KAP may wrap file bytes in a primitive Java byte array. Only read
        # the fixed header, the four-byte length, and the bytes it describes.
        length_start = len(JAVA_BYTE_ARRAY_HEADER)
        data_start = length_start + 4
        if not content.startswith(JAVA_BYTE_ARRAY_HEADER) or len(content) < data_start:
            raise KapError("KAP returned an unsupported attachment wrapper.")
        length = int.from_bytes(content[length_start:data_start], "big", signed=True)
        if length != len(content) - data_start:
            raise KapError("KAP returned an invalid attachment length.")
        content = content[data_start:]

    if not content or (content_type == "application/pdf" and not content.startswith(b"%PDF-")):
        raise KapError("KAP returned invalid attachment bytes.")
    return content


def download_attachment(file_id, output):
    content_type, content = fetch_response(f"/api/file/download/{file_id}", "*/*")
    content = attachment_bytes(content_type, content)
    try:
        file = output.open("xb")
        try:
            with file:
                file.write(content)
        except OSError:
            output.unlink(missing_ok=True)
            raise
    except OSError as error:
        raise KapError(f"Could not write attachment: {error}") from error
    return {"objId": file_id, "path": str(output), "bytes": len(content)}


def oid(value):
    if not re.fullmatch(r"[0-9a-fA-F]{32}", value):
        raise argparse.ArgumentTypeError("use a 32-character KAP identifier")
    return value


def iso_date(value):
    try:
        parsed = date.fromisoformat(value)
        if parsed.isoformat() == value:
            return parsed
    except ValueError:
        pass
    raise argparse.ArgumentTypeError("use a valid date in YYYY-MM-DD format")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)

    search = commands.add_parser("search", help="find a company by name or stock code")
    search.add_argument("query")

    listings = commands.add_parser("list", help="list company disclosures in a date range")
    listings.add_argument("member_oid", type=oid, help="mkkMemberOid returned by search")
    listings.add_argument("start", type=iso_date, metavar="START")
    listings.add_argument("end", type=iso_date, metavar="END")

    detail = commands.add_parser("detail", help="show disclosure metadata and attachment links")
    detail.add_argument("index", type=int, help="disclosureIndex returned by list")
    detail.add_argument("--body", action="store_true", help="include the disclosure's HTML body")

    attachment = commands.add_parser("attachment", help="save an attachment to a new file")
    attachment.add_argument("file_id", type=oid, help="objId returned by detail")
    attachment.add_argument("output", type=Path)

    args = parser.parse_args()
    try:
        if args.command == "search":
            query = args.query.strip()
            if not query:
                search.error("enter a company name or stock code")
            result = fetch_rows(f"/api/member/filter/{quote(query, safe='')}")
        elif args.command == "list":
            if args.start > args.end:
                listings.error("START must be on or before END")
            result = list_disclosures(args.member_oid, args.start, args.end)
        elif args.command == "detail":
            if args.index <= 0:
                detail.error("index must be a positive integer")
            result = disclosure_detail(args.index, args.body)
        else:
            result = download_attachment(args.file_id, args.output)
    except KapError as error:
        parser.exit(1, f"kap: {error}\n")
    except (KeyError, TypeError, AttributeError):
        parser.exit(1, "kap: KAP returned an unexpected JSON structure.\n")

    json.dump(result, sys.stdout, ensure_ascii=False, indent=2)
    print()


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
