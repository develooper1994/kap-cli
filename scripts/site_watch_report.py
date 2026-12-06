"""Turn the output of `kapetl check --bundle --format json` into a GitHub issue body.

Usage: python scripts/site_watch_report.py OUTPUT.json EXIT_CODE RUN_URL
Prints the issue body and writes `problem=true|false` and `blocked_only=true|false` to
$GITHUB_OUTPUT (when set). A problem is a check that reports `changed` or `error`, or an API path
in the site's scripts that api-reference.json does not know. Checks that only report `blocked`
(rate limiting or bot protection) are not a site change and do not open an issue.
"""

import json
import os
import sys


def documents(text):
    decoder = json.JSONDecoder()
    i, out = 0, []
    while True:
        while i < len(text) and text[i].isspace():
            i += 1
        if i >= len(text):
            return out
        value, i = decoder.raw_decode(text, i)
        out.append(value)


def main():
    path, code, run_url = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    with open(path, encoding="utf-8") as f:
        docs = documents(f.read())
    checks = next((d for d in docs if isinstance(d, list)), [])
    bundle = next((d for d in docs if isinstance(d, dict)), {})
    failed = [c for c in checks if c.get("status") not in ("ok", "blocked")]
    blocked = [c for c in checks if c.get("status") == "blocked"]
    new = bundle.get("new", [])
    problem = bool(failed or new) or (code not in (0, 2)) or not checks
    blocked_only = bool(blocked) and not failed and not new and code in (0, 2)

    lines = [
        "Günlük `kapetl check --bundle` çalıştırması KAP sitesinde bir değişiklik buldu.",
        f"Son çalıştırma: {run_url} (çıkış kodu {code})",
        "",
    ]
    if not checks:
        lines += ["Komut denetim sonucu üretmedi; çalıştırma günlüğüne bakın.", ""]
    if failed:
        lines += ["## Başarısız denetimler", "", "| denetim | durum | ayrıntı |", "| --- | --- | --- |"]
        for c in failed:
            detail = str(c.get("detail", "")).replace("|", "\\|").replace("\n", " ")
            lines.append(f"| `{c.get('check')}` | {c.get('status')} | {detail} |")
        lines.append("")
    if new:
        lines += ["## Sitenin betiklerinde yeni API yolları", ""]
        lines += [f"- `{p}`" for p in new]
        lines.append("")
    if bundle.get("not_seen"):
        lines += ["<details><summary>Betiklerde görülmeyen bilinen yollar (bilgi)</summary>", ""]
        lines += [f"- `{p}`" for p in bundle["not_seen"]]
        lines += ["", "</details>", ""]
    lines += [
        "Düzeltme için README’deki `check` açıklamasına ve "
        "[api-reference.json](../blob/main/rust/crates/cli/api-reference.json) dosyasına bakın. "
        "Sorun geçtiğinde bu kayıt bir sonraki çalıştırmada kendiliğinden kapanır.",
    ]
    print("\n".join(lines))
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a", encoding="utf-8") as f:
            f.write(f"problem={'true' if problem else 'false'}\n")
            f.write(f"blocked_only={'true' if blocked_only else 'false'}\n")


if __name__ == "__main__":
    main()
