"""Offline tests of the Python package (no network)."""

import io
import json
import pathlib
import zipfile

import pytest

import kapetl

DATA = pathlib.Path(__file__).resolve().parents[3] / "tests" / "data"


def test_parse_statement_matches_the_reference_output():
    parsed = kapetl.parse_statement((DATA / "asels.xls").read_bytes())
    expected = json.loads((DATA / "asels.expected.json").read_text(encoding="utf-8"))
    assert parsed["meta"]["currency"] == expected["meta"]["currency"]
    assert len(parsed["rows"]) == len(expected["rows"])
    assert parsed["rows"][0]["label"] == expected["rows"][0]["label"]


def test_database_offline_round_trip(tmp_path):
    archive = tmp_path / "market.zip"
    with zipfile.ZipFile(archive, "w") as zf:
        zf.writestr("ASELS_1500_2025_4.xls", (DATA / "asels.xls").read_bytes())
    db = kapetl.Database(tmp_path / "kap.sqlite")
    assert db.load_archive(archive) == 1
    assert db.load_archive(archive) == 0
    rows = db.query("SELECT stock_code, year, period FROM statements")
    assert rows == [{"stock_code": "ASELS", "year": 2025, "period": 4}]
    assert db.status()["counts"]["statements"] == 1
    assert any(r["table_name"] == "statement_cells" for r in db.sources())
    with pytest.raises(kapetl.KapError):
        db.query("DELETE FROM statements")
    with pytest.raises(kapetl.KapError):
        db.company("no such company")


def test_in_memory_database_keeps_loaded_data(tmp_path):
    archive = tmp_path / "market.zip"
    with zipfile.ZipFile(archive, "w") as zf:
        zf.writestr("ASELS_1500_2025_4.xls", (DATA / "asels.xls").read_bytes())
    db = kapetl.Database(":memory:")
    assert db.load_archive(archive) == 1
    assert db.load_archive(archive) == 0
    assert db.status()["counts"]["statements"] == 1


def test_jobs_use_the_database_opened_before_a_directory_change(tmp_path, monkeypatch):
    archive = tmp_path / "market.zip"
    with zipfile.ZipFile(archive, "w") as zf:
        zf.writestr("ASELS_1500_2025_4.xls", (DATA / "asels.xls").read_bytes())
    (tmp_path / "a").mkdir()
    (tmp_path / "b").mkdir()
    monkeypatch.chdir(tmp_path / "a")
    db = kapetl.Database("kap.sqlite")
    monkeypatch.chdir(tmp_path / "b")
    assert db.load_archive(archive) == 1
    assert db.status()["counts"]["statements"] == 1
    assert not (tmp_path / "b" / "kap.sqlite").exists()


def test_documents_and_helpers():
    result = kapetl.analyse_document(b"Temett\xc3\xbc da\xc4\x9f\xc4\xb1t\xc4\xb1m\xc4\xb1", file_name="a.txt",
                                     title="Kar Payı Dağıtımına İlişkin Bildirim")
    assert result["kind"] == "text"
    assert result["report_type"] == "dividend"
    assert kapetl.fold("Türk Hava Yolları") == "turk hava yollari"
    assert any(e["id"] == "disclosure_list_main" for e in kapetl.api_reference())


def test_cli_entry_point(tmp_path, capfd):
    code = kapetl.cli(["kapetl", "--db", str(tmp_path / "x.sqlite"), "sources", "--format", "json"])
    assert code == 0
    assert "statement_cells" in capfd.readouterr().out  # Rust writes to the process stdout
    assert kapetl.cli(["kapetl", "no-such-command"]) == 2
