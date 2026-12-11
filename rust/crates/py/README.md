# kapetl

[![Release](https://img.shields.io/github/v/release/develooper1994/kap-cli?include_prereleases&sort=semver)](https://github.com/develooper1994/kap-cli/releases)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/develooper1994/kap-cli/badge)](https://scorecard.dev/viewer/?uri=github.com/develooper1994/kap-cli)

Browserless ETL for public data from KAP ([kap.org.tr](https://www.kap.org.tr)), Turkey's Public Disclosure Platform, into one offline SQLite file. Companies, funds, indices, sectors, financial statements, disclosures and their attachments, expected filings and corporate actions. No browser, cookies or API key. The core is Rust: a single binary for servers, CI and scheduled jobs, also usable from Python.

Companies, indices, periods and statement items are given by code or name (`ASELS`, `aselsan`, `"BIST 30"`, `yıllık`); KAP's internal ids are never needed.

## Install

| Way | Command |
| --- | --- |
| Python | `pip install kapetl` (the `kapetl` command and `import kapetl`; CPython 3.9+, no Rust needed) |
| Rust | `cargo install kapetl` (Rust 1.89+) |
| Binary | an archive for your platform from [Releases](https://github.com/develooper1994/kap-cli/releases) |

## Examples

```console
kapetl build --since 2024-01-01                       # create the offline database (resumable)
kapetl update                                         # daily: new disclosures, texts, statements
kapetl financials aselsan --period yıllık --format csv
kapetl news "iş bankası" --days 30 --format json
kapetl sql "SELECT stock_code, title FROM v_companies WHERE listing = 'traded'"
```

```python
import kapetl

db = kapetl.Database()             # $KAPETL_DB or the user data directory
db.update()                        # network: paced, one request at a time
db.company("ASELSAN")
db.financials("ASELSAN", year="2025", period="yıllık")["rows"][:5]
db.query("SELECT count(*) AS n FROM statement_cells")   # read-only SQL
```

Read methods (`find`, `company`, `financials`, `news`, `search`, `calendar`) only read the local database; pass `refresh=True` to fetch what is newer from KAP first. Rows come back as lists of `dict`, ready for `pandas.DataFrame`. Failures raise `kapetl.KapError`; rate limiting by the site raises `kapetl.BlockedError`.

## Offline CLI and HTTP quickstart for agents

Use a disposable database to try the installed command without contacting KAP.
These commands use Bash, Python's standard library and curl. The fixture below
is synthetic; it does not contain real financial data.

```bash
kapetl capabilities --format json               # no database or KAP connection
db="$(mktemp -d)/demo.sqlite"
kapetl --db "$db" init
python - "$db" <<'PYTHON'
import sqlite3
import sys

with sqlite3.connect(sys.argv[1]) as db:
    db.execute(
        "INSERT INTO companies (mkk_member_oid, title, stock_code) VALUES (?, ?, ?)",
        ("release-smoke", "ASELSAN SMOKE FIXTURE", "ASELS"),
    )
PYTHON
kapetl --db "$db" find aselsan --format json
kapetl --db "$db" serve
```

The server listens on `127.0.0.1:8765` by default. Keep it on loopback and do
not pass `--live` for this example. In another terminal:

```bash
curl -fsS http://127.0.0.1:8765/v1/capabilities
curl -fsS http://127.0.0.1:8765/status
curl -fsSG http://127.0.0.1:8765/find --data-urlencode 'q=aselsan' --data-urlencode 'limit=3'
```

The CLI and HTTP capability responses are identical. The response declares product `kap`, API version `v1`, read source
`local`, and the `getCapabilities` operation. In the legacy server mode shown
above, `datasets` is empty and `/status` and `/find` remain unversioned.
To query the versioned disclosure endpoint and archive status, start
`kapetl serve --local` instead; see the
[local API examples](https://github.com/develooper1994/kap-cli/blob/main/API-USAGE.md). The search should
return the synthetic `ASELS` record. Stop the server with Ctrl+C when finished.

In automation, choose explicit argument arrays, parse JSON only after checking
the exit code or HTTP status, and set a timeout. A local result describes the
contents of that database, not what was most recently published at KAP. The
local route catalogue is `GET /`; the repository's `API.md` inventories the
upstream KAP site instead. To refresh real data, run a separate `kapetl update`
job; it contacts KAP, unlike the fixture and local queries above.

## More

The full documentation is in Turkish: [README](https://github.com/develooper1994/kap-cli#readme), including the database tables, the read-only JSON API (`kapetl serve`), access limits and the stability promise. kapetl is not affiliated with KAP, MKK or Borsa İstanbul; use of KAP content is subject to KAP's terms.

License: MIT.
