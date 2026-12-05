"""HTTP access to the public KAP website, with pacing and retries."""

import json
import shutil
import time
from http.client import HTTPException
from urllib.error import HTTPError, URLError
from urllib.parse import quote
from urllib.request import Request, urlopen

from . import __version__

BASE_URL = "https://www.kap.org.tr"
USER_AGENT = f"kap-cli/{__version__} (+https://github.com/develooper1994/kap-cli)"

JAVA_STREAM_MAGIC = bytes.fromhex("ac ed 00 05")
JAVA_BYTE_ARRAY_HEADER = bytes.fromhex(
    "ac ed 00 05 75 72 00 02 5b 42 ac f3 17 f8 06 08 54 e0 02 00 00 78 70"
)


class KapError(Exception):
    """A KAP request failed or returned an unusable response."""

    def __init__(self, message, status=None):
        super().__init__(message)
        self.status = status


def segment(value):
    """Quote one path segment."""
    return quote(str(value), safe="")


def unwrap_java_bytes(content):
    """Remove the Java byte-array wrapper KAP puts around some files."""
    if not content.startswith(JAVA_STREAM_MAGIC):
        return content
    length_start = len(JAVA_BYTE_ARRAY_HEADER)
    data_start = length_start + 4
    if not content.startswith(JAVA_BYTE_ARRAY_HEADER) or len(content) < data_start:
        raise KapError("KAP returned an unsupported file wrapper.")
    length = int.from_bytes(content[length_start:data_start], "big", signed=True)
    if length != len(content) - data_start:
        raise KapError("KAP returned an invalid file length.")
    return content[data_start:]


class KapClient:
    """Small HTTP client for KAP.

    ``min_interval`` keeps a pause between requests so that bulk jobs stay
    polite. Transient failures (network errors, HTTP 429 and 502-504) are
    retried with exponential backoff. HTTP 500 is not retried because KAP
    also uses it for invalid input, such as a date range over 91 days.
    """

    RETRY_STATUSES = {429, 502, 503, 504}

    def __init__(self, lang="tr", base_url=BASE_URL, min_interval=0.5,
                 retries=3, timeout=60, opener=urlopen, sleep=time.sleep):
        if lang not in ("tr", "en"):
            raise ValueError("lang must be 'tr' or 'en'")
        self.lang = lang
        self.base_url = base_url.rstrip("/")
        self.min_interval = min_interval
        self.retries = retries
        self.timeout = timeout
        self._opener = opener
        self._sleep = sleep
        self._last = 0.0
        self.requests = 0

    def url(self, path):
        return f"{self.base_url}/{self.lang}/{path.lstrip('/')}"

    def _pace(self):
        wait = self.min_interval - (time.monotonic() - self._last)
        if wait > 0:
            self._sleep(wait)
        self._last = time.monotonic()

    def _open(self, path, payload=None, accept="application/json"):
        headers = {"Accept": accept, "Accept-Language": self.lang, "User-Agent": USER_AGENT}
        body = None
        if payload is not None:
            body = json.dumps(payload).encode("utf-8")
            headers["Content-Type"] = "application/json"
        attempt = 0
        while True:
            self._pace()
            self.requests += 1
            try:
                return self._opener(Request(self.url(path), data=body, headers=headers),
                                    timeout=self.timeout)
            except HTTPError as error:
                if error.code in self.RETRY_STATUSES and attempt < self.retries:
                    attempt += 1
                    self._sleep(2 ** attempt)
                    continue
                raise KapError(f"KAP returned HTTP {error.code} for {path}.", error.code) from error
            except (URLError, HTTPException, OSError) as error:
                if attempt < self.retries:
                    attempt += 1
                    self._sleep(2 ** attempt)
                    continue
                raise KapError(f"Could not reach KAP for {path}: {error}") from error

    def get_bytes(self, path, payload=None, accept="*/*"):
        """Return (content_type, bytes)."""
        with self._open(path, payload, accept) as response:
            return response.headers.get_content_type(), response.read()

    def get_json(self, path, payload=None):
        content_type, content = self.get_bytes(path, payload, "application/json")
        if content_type != "application/json":
            raise KapError(f"KAP returned {content_type} instead of JSON for {path}.")
        try:
            return json.loads(content)
        except ValueError as error:
            raise KapError(f"KAP returned invalid JSON for {path}.") from error

    def get_text(self, path):
        content_type, content = self.get_bytes(path, accept="text/html")
        return content.decode("utf-8", "replace")

    def download(self, path, destination, payload=None):
        """Stream a response to ``destination``. Returns the byte count."""
        with self._open(path, payload, "*/*") as response, open(destination, "wb") as file:
            shutil.copyfileobj(response, file, 1024 * 1024)
            return file.tell()
