"""HTTP access to the public KAP website, with pacing and retries."""

import json
import shutil
import time
from http.client import HTTPException
from http.cookiejar import CookieJar
from urllib.error import HTTPError, URLError
from urllib.parse import quote
from urllib.request import HTTPCookieProcessor, Request, build_opener

from . import __version__

BASE_URL = "https://www.kap.org.tr"
USER_AGENT = f"kap-cli/{__version__} (+https://github.com/develooper1994/kap-cli)"

# KAP's file/download returns the file as a serialized Java ``byte[]``
# (java.io.ObjectOutputStream) instead of raw bytes. The constants below come
# from the Java Object Serialization Specification, chapter 6.
STREAM_MAGIC = 0xACED
STREAM_VERSION = 5
TC_NULL = 0x70
TC_CLASSDESC = 0x72
TC_ENDBLOCKDATA = 0x78
TC_ARRAY = 0x75
BYTE_ARRAY_CLASS = "[B"


WAF_HINT = ("The site may be limiting automated requests (WAF / bot protection). "
            "Stop for a while, raise --interval (e.g. 2), and do not run jobs in parallel.")


class KapError(Exception):
    """A KAP request failed or returned an unusable response."""

    def __init__(self, message, status=None, blocked=False):
        super().__init__(message)
        self.status = status
        self.blocked = blocked  # rate limited or refused by the site's protection


def segment(value):
    """Quote one path segment."""
    return quote(str(value), safe="")


def unwrap_java_bytes(content):
    """Return the payload of a serialized Java ``byte[]``; other content as is.

    Layout: magic, version, TC_ARRAY, TC_CLASSDESC, class name ("[B"),
    serialVersionUID (8 bytes), flags (1), field count (2), TC_ENDBLOCKDATA,
    superclass TC_NULL, element count (4, big endian), then the bytes.
    """
    if len(content) < 4 or int.from_bytes(content[:2], "big") != STREAM_MAGIC:
        return content
    try:
        if int.from_bytes(content[2:4], "big") != STREAM_VERSION:
            raise ValueError("version")
        position = 4
        if content[position] != TC_ARRAY or content[position + 1] != TC_CLASSDESC:
            raise ValueError("not an array")
        position += 2
        name_length = int.from_bytes(content[position:position + 2], "big")
        position += 2
        name = content[position:position + name_length].decode("utf-8")
        position += name_length
        if name != BYTE_ARRAY_CLASS:
            raise ValueError(f"array of {name}")
        position += 8 + 1  # serialVersionUID, flags
        fields = int.from_bytes(content[position:position + 2], "big")
        position += 2
        if fields != 0 or content[position] != TC_ENDBLOCKDATA or content[position + 1] != TC_NULL:
            raise ValueError("class description")
        position += 2
        if len(content) < position + 4:
            raise ValueError("truncated header")
        length = int.from_bytes(content[position:position + 4], "big", signed=True)
        position += 4
    except (IndexError, ValueError, UnicodeDecodeError) as error:
        raise KapError(f"KAP returned an unsupported file wrapper ({error}).") from error
    if length != len(content) - position:
        raise KapError("KAP returned an invalid file length.")
    return content[position:]


class KapClient:
    """Small HTTP client for KAP.

    ``min_interval`` keeps a pause between requests so that bulk jobs stay
    polite. Transient failures (network errors, HTTP 429 and 502-504) are
    retried with exponential backoff. HTTP 500 is not retried because KAP
    also uses it for invalid input, such as a date range over 91 days.
    """

    RETRY_STATUSES = {429, 502, 503, 504}

    def __init__(self, lang="tr", base_url=BASE_URL, min_interval=0.5,
                 retries=3, timeout=60, opener=None, sleep=time.sleep):
        if lang not in ("tr", "en"):
            raise ValueError("lang must be 'tr' or 'en'")
        self.lang = lang
        self.base_url = base_url.rstrip("/")
        self.min_interval = min_interval
        self.retries = retries
        self.timeout = timeout
        # Keep cookies like a browser does: the site sets load balancer and
        # bot-protection cookies, and dropping them makes requests look odd.
        self.cookies = CookieJar()
        self._opener = opener or build_opener(HTTPCookieProcessor(self.cookies)).open
        self._sleep = sleep
        self._last = 0.0
        self.requests = 0

    def pause(self, seconds):
        """Extra wait before a heavy request (e.g. a per-company archive)."""
        if seconds > 0:
            self._sleep(seconds)

    def url(self, path):
        """'api/...' is under the language prefix; '/_next/...' is a site path."""
        if path.startswith("/"):
            return f"{self.base_url}{path}"
        return f"{self.base_url}/{self.lang}/{path}"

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
                limit = self.retries + (2 if error.code == 429 else 0)
                if error.code in self.RETRY_STATUSES and attempt < limit:
                    attempt += 1
                    self._sleep(self._backoff(error, attempt))
                    continue
                blocked = error.code in (403, 429)
                message = f"KAP returned HTTP {error.code} for {path}."
                raise KapError(f"{message} {WAF_HINT}" if blocked else message, error.code,
                               blocked) from error
            except (URLError, HTTPException, OSError) as error:
                if attempt < self.retries:
                    attempt += 1
                    self._sleep(2 ** attempt)
                    continue
                raise KapError(f"Could not reach KAP for {path}: {error}") from error

    @staticmethod
    def _backoff(error, attempt):
        """Seconds to wait before retry ``attempt``. HTTP 429 (rate limit) waits
        longer and honours Retry-After when KAP sends it."""
        if error.code != 429:
            return 2 ** attempt
        wait = 10 * 2 ** (attempt - 1)  # 10, 20, 40, 80, 160 s
        try:
            wait = max(wait, int(error.headers.get("Retry-After", 0)))
        except (TypeError, ValueError, AttributeError):
            pass
        return min(wait, 300)

    def get_bytes(self, path, payload=None, accept="*/*"):
        """Return (content_type, bytes)."""
        with self._open(path, payload, accept) as response:
            return response.headers.get_content_type(), response.read()

    def get_json(self, path, payload=None):
        content_type, content = self.get_bytes(path, payload, "application/json")
        if content_type != "application/json":
            if content_type == "text/html":  # a challenge or block page instead of data
                raise KapError(f"KAP returned an HTML page instead of JSON for {path}. "
                               f"{WAF_HINT}", blocked=True)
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
