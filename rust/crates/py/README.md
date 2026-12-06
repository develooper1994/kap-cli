# kapetl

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

Rows come back as lists of `dict`, ready for `pandas.DataFrame`. Failures raise `kapetl.KapError`; rate limiting by the site raises `kapetl.BlockedError`.

## More

The full documentation is in Turkish: [README](https://github.com/develooper1994/kap-cli#readme), including the database tables, the read-only JSON API (`kapetl serve`), access limits and the stability promise. kapetl is not affiliated with KAP, MKK or Borsa İstanbul; use of KAP content is subject to KAP's terms.

License: MIT.
