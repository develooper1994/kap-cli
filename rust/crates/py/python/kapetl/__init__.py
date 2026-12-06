"""kapetl: public KAP (kap.org.tr) data in an offline SQLite database.

The work is done by the Rust core; this package gives Python (scripts, notebooks,
an AI's code-act sandbox) the same database and jobs as the ``kapetl`` command.

>>> import kapetl
>>> db = kapetl.Database()              # $KAPETL_DB or the platform data dir
>>> db.update()                         # network: bring it up to date
>>> db.financials("aselsan", period="yıllık")["rows"][:3]
>>> db.query("SELECT stock_code, title FROM v_companies WHERE listing = 'traded' LIMIT 5")

Companies, funds, indices, sectors, periods and items are given by code or name.
KAP publishes disclosures, not market prices: take fund prices from tefas-cli
(https://github.com/develooper1994/tefas-cli) and asset prices from a market data source.
"""

import sys

from ._kapetl import (
    BlockedError,
    Database,
    KapError,
    __version__,
    analyse_document,
    api_reference,
    cli,
    default_db_path,
    fold,
    parse_statement,
)

__all__ = [
    "BlockedError",
    "Database",
    "KapError",
    "__version__",
    "analyse_document",
    "api_reference",
    "cli",
    "default_db_path",
    "fold",
    "main",
    "parse_statement",
]


def main() -> None:
    """Entry point of the ``kapetl`` console script."""
    sys.exit(cli(["kapetl", *sys.argv[1:]]))
