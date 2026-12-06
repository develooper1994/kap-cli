# KAP local API: usage examples

`kapetl serve` exposes the contents of a local SQLite database as a read-only JSON
HTTP API. It listens at `http://127.0.0.1:8765` by default. Keep it on loopback:
the service does not authenticate clients. The examples below do not contact KAP
and do not use an API key. [API.md](API.md) is a separate reference for the
upstream KAP website, not the local HTTP service.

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
