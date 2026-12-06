# KAP local API: usage examples

`kapetl serve` exposes the contents of a local SQLite database as a read-only JSON
HTTP API. It listens at `http://127.0.0.1:8765` by default. Keep it on loopback:
the service does not authenticate clients. The examples below do not contact KAP
and do not use an API key. [API.md](API.md) is a separate reference for the
upstream KAP website, not the local HTTP service.

## Query a local archive from the CLI

```bash
kapetl --db kap.sqlite query disclosures \
  --symbol ASELS --from 2026-12-01 --to 2026-12-03 --format json
```

This command reads an existing archive without migrating it or contacting KAP.
Both dates are inclusive Turkish calendar dates (up to 3,660 days). Symbols
accept 1–16 ASCII letters, digits, hyphens or underscores and are normalized
to uppercase. A response includes
`api_version`, `dataset`, `source`, the normalized `query`, `coverage`, and
`rows` (earliest first; equal times are ordered by ascending disclosure index).
`coverage.state` is `unknown`: an empty list means no matching rows in this
archive, not that KAP published nothing. A missing archive is an error. Shorten
the interval if it matches more than 1,000 rows.

## Run the same query via the versioned local API

The [OpenAPI specification](docs/openapi.yml) describes the read-only v1 routes.

```bash
kapetl --db kap.sqlite serve --local --port 8765
# In another terminal:
curl -fsS http://127.0.0.1:8765/v1/capabilities
curl -fsS http://127.0.0.1:8765/v1/status
curl -fsS 'http://127.0.0.1:8765/v1/datasets/disclosures?symbol=ASELS&from=2026-12-01&to=2026-12-03'
```

The query and capabilities routes never fetch from KAP. The server starts even
without an archive, but a dataset request then returns HTTP 503
(`archive_missing`). Invalid filters and over-limit results return HTTP 400
(`invalid_query`) and 422 (`row_limit`), respectively, as
`application/problem+json`. Do not pass `--live` with `--local`. Existing
unversioned endpoints remain available from the legacy `serve` mode below.
The same status is available with `kapetl --db kap.sqlite status --local --format json`.
It reports `coverage_days: null` because verified day coverage is not tracked.
`last_run` is `null` until a canonical `update disclosures` or
`backfill disclosures` attempt completes and records its outcome and UTC time.
The last successful commit wins; failed or partial attempts and legacy runs do
not replace that record. This is evidence that a scoped attempt completed,
not a claim about dataset freshness, calendar coverage, or changed rows.
Missing or incompatible archives return the same typed errors as dataset queries.

See the [shared CLI contract](https://github.com/develooper1994/tefas-cli/issues/22).


## Compare CLI and HTTP results from Python

Use the disposable database from **Make a disposable database** below. If you
started the legacy server for that example, stop it with Ctrl+C first. Start
the versioned server over the same database:

```bash
kapetl --db kap-api-demo/demo.sqlite serve --local --port 8765
```

Run the following Python 3 standard-library example from the same working
directory in another terminal. The date range includes a freshly seeded
fixture; change it if you are using an older archive. This example runs
kapetl and calls the loopback API directly. It does not use the native Python
bindings, write to the archive, or fall back to a live source.

```python
from contextlib import closing
from datetime import date, timedelta
from http.client import HTTPConnection
import json
import subprocess
from urllib.parse import urlencode

DB = "kap-api-demo/demo.sqlite"
PORT = 8765
today = date.today()
params = {
    "symbol": "ASELS",
    "from": (today - timedelta(days=1)).isoformat(),
    "to": today.isoformat(),
}

def cli_json(*args):
    completed = subprocess.run(
        ["kapetl", "--db", DB, *args],
        check=True,
        stdout=subprocess.PIPE,
        timeout=10,
    )
    return json.loads(completed.stdout)

def http_json(path):
    with closing(HTTPConnection("127.0.0.1", PORT, timeout=5)) as conn:
        conn.request("GET", path)
        with closing(conn.getresponse()) as response:
            if response.status != 200:
                code = response.reason
                content_type = response.getheader("Content-Type", "").split(";", 1)[0]
                if content_type == "application/problem+json":
                    code = json.load(response)["code"]
                raise RuntimeError(f"HTTP {response.status}: {code}")
            return json.load(response)

query = cli_json(
    "query", "disclosures", "--symbol", params["symbol"],
    "--from", params["from"], "--to", params["to"], "--format", "json",
)
status = cli_json("status", "--local", "--format", "json")
if query != http_json("/v1/datasets/disclosures?" + urlencode(params)):
    raise RuntimeError("CLI and HTTP disclosure results differ")
if status != http_json("/v1/status"):
    raise RuntimeError("CLI and HTTP archive status differ")
print(json.dumps({"query": query, "status": status}, ensure_ascii=False))
```

## Explicitly update company disclosures

Unlike the read examples above, these two commands contact KAP and write to the
local archive. They fetch company disclosure headers only; they don't fetch
funds, filing bodies, financial statements or company reference metadata.

```bash
kapetl --db kap.sqlite update disclosures
kapetl --db kap.sqlite backfill disclosures --from 2026-11-01 --to 2026-11-30
```

`update disclosures` requests the latest 30 Turkish calendar days (including
today). Backfill takes inclusive ISO dates from 2009-01-01 through today and at
most 3,660 days. If the archive has no company identity data, run
`kapetl --db kap.sqlite reference` separately before querying by symbol.
The original `update` without a dataset still runs the legacy full update.

Once ingestion is attempted, both commands return a JSON receipt with the
effective date range. An `updated` receipt means every requested window was
processed, not that any records changed or the upstream history is complete.
Invalid arguments or an archive that cannot be opened fail before ingestion
and do not emit a receipt. Counts are `null` because uniqueness of changed rows and verified
day coverage are not tracked. On `partial` or `failed`, the exit code is 1;
successful windows remain in SQLite. Fix the reported problem and repeat the
range; rows are upserted by disclosure ID.

## Make a disposable database

Run these commands in Bash (Git Bash on Windows also works) with `kapetl`, Python
and curl available. The first block refuses to overwrite an existing demo
directory. The company and disclosure below are synthetic; don't use their
output as research data.

```bash
python - <<'PYTHON'
from pathlib import Path
import sqlite3
import subprocess

root = Path("kap-api-demo")
root.mkdir()
path = root / "demo.sqlite"
subprocess.run(["kapetl", "--db", str(path), "init"], check=True)
with sqlite3.connect(path) as db:
    db.execute(
        "INSERT INTO companies (mkk_member_oid, title, stock_code, member_type, state)"
        " VALUES (?, ?, ?, ?, ?)",
        ("demo-asels", "ASELSAN TEST FIXTURE", "ASELS", "IGS", "A"),
    )
    db.execute(
        "INSERT INTO disclosures (disclosure_index, publish_time, mkk_member_oid, "
        "stock_code, company_title, title, summary, disclosure_class)"
        " VALUES (?, datetime('now', 'localtime'), ?, ?, ?, ?, ?, ?)",
        (900000001, "demo-asels", "ASELS", "ASELSAN TEST FIXTURE",
         "Synthetic disclosure", "A local test row, not a filing.", "ODA"),
    )
PYTHON
kapetl --db kap-api-demo/demo.sqlite serve
```

Leave the server running and open another terminal. Do not add `--live`: it
enables the separate `/latest` route, which sends live requests to KAP. Stop the
demo server with Ctrl+C when finished.

## Query the API with curl

```bash
curl -fsS --max-time 5 http://127.0.0.1:8765/status
curl -fsSG --max-time 5 http://127.0.0.1:8765/find --data-urlencode 'q=aselsan' --data-urlencode 'limit=3'
curl -fsSG --max-time 5 http://127.0.0.1:8765/company --data-urlencode 'name=ASELS'
curl -fsSG --max-time 5 http://127.0.0.1:8765/news --data-urlencode 'name=ASELS' --data-urlencode 'days=7' --data-urlencode 'limit=5'
```

`/status` returns local counts, update markers and recent runs. `/find` returns
an array of matches; the fixture returns code `ASELS`. `/company` returns one
object. `/news` returns an array whose first fixture row is titled
`Synthetic disclosure`. Links in the synthetic output are not real filings.
Use `GET /` for the local route list or `GET /sources` for dataset origins.

## Call the same endpoints from Python

This example uses only the standard library. Keep the loopback address fixed,
encode query parameters, bound request time, and handle HTTP status before
using the response. It reads the fixture through HTTP; it does not open the
database file directly.

```python
import json
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import urlopen

BASE = "http://127.0.0.1:8765"

def get(path, **params):
    query = "?" + urlencode(params) if params else ""
    try:
        with urlopen(BASE + path + query, timeout=5) as response:
            return json.load(response)
    except HTTPError as error:
        problem = json.load(error)
        raise RuntimeError(f"HTTP {error.code}: {problem['error']}") from error

matches = get("/find", q="aselsan", limit=3)
if not matches:
    raise RuntimeError("Company not found in this local database")
code = matches[0]["code"]
company = get("/company", name=code)
news = get("/news", name=code, days=7, limit=5)
print(json.dumps({"company": company["name"], "disclosures": news}, ensure_ascii=False))
```

A result describes the local snapshot, not current KAP coverage. An empty array
does not prove that no filings exist. For real data, use a separate
`kapetl update` job to refresh your own database, then query the local server. A
refresh contacts KAP; these read requests do not.
