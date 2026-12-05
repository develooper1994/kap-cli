"""Browserless ETL for the public KAP (Kamuyu Aydınlatma Platformu) website.

Extract with :mod:`kapetl.api`, parse with :mod:`kapetl.parse`, load into
SQLite with :mod:`kapetl.db`, and orchestrate with :mod:`kapetl.pipeline`.
Run ``python -m kapetl --help`` for the command line.
"""

__version__ = "0.2.0"
