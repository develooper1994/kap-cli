"""Turn what people type (codes, names, period words) into KAP identifiers.

Users should never need an mkkMemberOid, a period number or an XBRL id:
``ASELS``, ``aselsan``, ``BIST 30``, ``yıllık`` and ``Toplam Varlıklar`` all
resolve against the loaded reference tables. Ambiguous input raises an error
that lists the candidates instead of guessing.
"""

import re

from .client import KapError

_FOLD = str.maketrans({"ç": "c", "ğ": "g", "ı": "i", "ö": "o", "ş": "s", "ü": "u",
                       "â": "a", "î": "i", "û": "u"})
_DROP = re.compile(r"\b(a\s*s|t\s*a\s*s|anonim sirketi|sanayi|ve|ticaret|san|tic)\b")


def fold(text):
    """Lower case, Turkish aware, without diacritics or punctuation."""
    text = (text or "").replace("İ", "i").replace("I", "ı").lower().translate(_FOLD)
    return " ".join(re.sub(r"[^0-9a-z]+", " ", text).split())


def _loose(text):
    return " ".join(_DROP.sub(" ", fold(text)).split())


def _codes(stock_code):
    return [c.strip().upper() for c in re.split(r"[,\s]+", stock_code or "") if c.strip()]


class Ambiguous(KapError):
    pass


def _pick(term, candidates, label, describe):
    """candidates: list of (score, key, row). Lower score is a better match."""
    if not candidates:
        raise KapError(f"No {label} matches '{term}'. Try `find {term}`.")
    candidates.sort(key=lambda c: c[0])
    best = [c for c in candidates if c[0] == candidates[0][0]]
    unique = {c[1]: c for c in best}
    if len(unique) == 1:
        return best[0][2]
    shown = "\n  ".join(describe(c[2]) for c in list(unique.values())[:10])
    plural = {"company": "companies", "index": "indices"}.get(label, label + "s")
    raise Ambiguous(f"'{term}' matches several {plural}:\n  {shown}\nUse a code or a longer name.")


def _match_score(term, code_list, name):
    """0 exact code, 1 exact name, 2 name starts with the words, 3 name starts
    with the text, 4 every word appears as a word, 5 every word appears."""
    folded, loose_term = fold(term), _loose(term)
    if term.strip().upper() in code_list:
        return 0
    name_f, name_l = fold(name), _loose(name)
    if not folded:
        return None
    if folded == name_f or (loose_term and loose_term == name_l):
        return 1
    for probe, target in ((folded, name_f), (loose_term, name_l)):
        if probe and (target + " ").startswith(probe + " "):
            return 2
    if name_f.startswith(folded) or (loose_term and name_l.startswith(loose_term)):
        return 3
    words = loose_term.split() or folded.split()
    name_words = name_l.split() + name_f.split()
    if all(w in name_words for w in words):
        return 4
    if all(w in name_l or w in name_f for w in words):
        return 5
    return None


def company(store, term, active_first=True):
    """Return the companies row for a stock code, name fragment or mkkMemberOid."""
    term = term.strip()
    if re.fullmatch(r"[0-9a-fA-F]{32}", term):
        rows = store.query("SELECT * FROM companies WHERE mkk_member_oid = ?", (term.lower(),))
        if rows:
            return rows[0]
    rows = store.query("SELECT mkk_member_oid, title, stock_code, member_type, state "
                       "FROM companies")
    if not rows:
        raise KapError("No companies are loaded. Run `reference` (or `build`) first.")
    candidates = []
    for row in rows:
        score = _match_score(term, _codes(row["stock_code"]), row["title"])
        if score is not None:
            # prefer listed and active companies when the text fits several
            rank = score * 4 + (0 if row["member_type"] == "IGS" else 1) + \
                (0 if row["state"] == "A" or not active_first else 2)
            candidates.append((rank, row["mkk_member_oid"], row))
    return _pick(term, candidates, "company",
                 lambda r: f"{r['stock_code'] or '-':12} {r['title']} ({r['member_type']}/{r['state']})")


def companies(store, terms):
    return [company(store, term) for term in terms]


def fund(store, term):
    term = term.strip()
    rows = store.query("SELECT fund_oid, code, name, fund_type, state, founder_title FROM funds")
    if not rows:
        raise KapError("No funds are loaded. Run `reference` (or `build`) first.")
    candidates = []
    for row in rows:
        score = _match_score(term, [(row["code"] or "").upper()], row["name"])
        if score is not None:
            candidates.append((score * 2 + (0 if row["state"] == "Y" else 1), row["fund_oid"], row))
    return _pick(term, candidates, "fund",
                 lambda r: f"{r['code'] or '-':6} {r['name']} ({r['fund_type']}/{r['state']})")


GROUP_SCHEMES = {"index": "indices", "sector": "sectors", "market": "markets"}


def group_members(store, scheme, term):
    """Companies in an index, sector or market given by (part of) its name."""
    names = [r["group_name"] for r in store.query(
        "SELECT DISTINCT group_name FROM company_groups WHERE scheme = ?", (scheme,))]
    if not names:
        raise KapError(f"No {scheme} lists are loaded. Run `reference` first.")
    candidates = []
    for name in names:
        score = _match_score(term, [], name)
        if score is None and fold(term).replace(" ", "") == fold(name).replace(" ", ""):
            score = 1
        if score is not None:
            candidates.append((score, name, name))
    group = _pick(term, candidates, scheme[:-1] if scheme != "indices" else "index", str)
    codes = [r["stock_code"] for r in store.query(
        "SELECT stock_code FROM company_groups WHERE scheme = ? AND group_name = ? "
        "ORDER BY position", (scheme, group))]
    found = []
    for code in codes:
        try:
            found.append(company(store, code))
        except KapError:
            pass  # a fund or bond in the market list, or an unlisted code
    return group, found


PERIOD_WORDS = {
    1: ("1", "3a", "3ay", "3aylik", "q1", "c1", "1c", "1ceyrek", "ilkceyrek", "ceyrek1"),
    2: ("2", "6a", "6ay", "6aylik", "q2", "c2", "2c", "h1", "yariyil", "ilkyari", "altiaylik"),
    3: ("3", "9a", "9ay", "9aylik", "q3", "c3", "3c", "dokuzaylik"),
    4: ("4", "12a", "12ay", "12aylik", "q4", "c4", "4c", "yillik", "yil", "annual", "fy",
        "yilsonu"),
}
PERIOD_LABELS = {1: "3 aylık", 2: "6 aylık", 3: "9 aylık", 4: "yıllık"}


def periods(text):
    """'yıllık', '6 aylık,yıllık', 'q1-q4', 'tümü', '1-4' -> [1..4]."""
    if not text:
        return [1, 2, 3, 4]
    result = []
    for part in re.split(r"[,;]+", text):
        if "-" in part:
            low, high = (periods(p)[0] for p in part.split("-", 1))
            result.extend(range(low, high + 1))
            continue
        key = fold(part).replace(" ", "")
        if key in ("tumu", "hepsi", "all", "tum", ""):
            result.extend([1, 2, 3, 4])
            continue
        number = next((n for n, words in PERIOD_WORDS.items() if key in words), None)
        if number is None:
            raise KapError(f"Unknown period '{part}'. Use 3 aylık, 6 aylık, 9 aylık or yıllık.")
        result.append(number)
    return sorted(set(result))


def years(text, today=None):
    """'2025', '2021-2025', 'son 3' / 'last3' -> list of years."""
    from datetime import date
    text = (text or "").strip()
    current = (today or date.today()).year
    if not re.fullmatch(r"[\d,\s-]+", text):
        text = fold(text).replace(" ", "")
    match = re.fullmatch(r"(son|last)(\d+)", text)
    if match:
        return list(range(current - int(match.group(2)) + 1, current + 1))
    result = []
    for part in text.replace(" ", "").split(","):
        if "-" in part:
            low, high = part.split("-", 1)
            result.extend(range(int(low), int(high) + 1))
        elif part:
            result.append(int(part))
    if not result:
        raise KapError("Give a year such as 2025, 2021-2025 or 'son 3'.")
    return result


DISCLOSURE_CLASS_WORDS = {
    "FR": ("fr", "finansal", "finansal rapor", "financial"),
    "ODA": ("oda", "ozel durum", "ozel", "material event"),
    "DUY": ("duy", "duzenleyici", "duzenleyici kurum", "regulatory"),
    "DG": ("dg", "diger", "other"),
    "CA": ("ca", "hak kullanimi", "hak", "corporate action"),
}


def disclosure_class(text):
    if not text:
        return None
    key = fold(text)
    for code, words in DISCLOSURE_CLASS_WORDS.items():
        if key in words:
            return code
    raise KapError(f"Unknown disclosure class '{text}'. Use finansal rapor, özel durum, "
                   "düzenleyici kurum, diğer or hak kullanımı.")


def items(store, terms, sector="GENERAL"):
    """Statement item ids from ids or labels ('Toplam Varlıklar', 'hasılat')."""
    rows = store.query("SELECT item_id, label FROM statement_items WHERE sector = ?", (sector,))
    if not rows:
        raise KapError("No statement items are loaded. Run `reference` first.")
    result = []
    for term in terms:
        candidates = []
        for row in rows:
            if term == row["item_id"]:
                candidates.append((0, row["item_id"], row))
                continue
            score = _match_score(term, [], row["label"] or "")
            if score is not None:
                candidates.append((score, row["item_id"], row))
        result.append(_pick(term, candidates, "statement item",
                            lambda r: f"{r['label']} ({r['item_id']})")["item_id"])
    return result


def search_all(store, text, limit=20):
    """Companies, funds, groups and items whose code or name fits ``text``."""
    found = []
    for row in store.query("SELECT stock_code, title, member_type, state FROM companies"):
        score = _match_score(text, _codes(row["stock_code"]), row["title"])
        if score is not None:
            found.append((score, {"type": "company", "code": row["stock_code"],
                                  "name": row["title"],
                                  "detail": f"{row['member_type']}/{row['state']}"}))
    for row in store.query("SELECT code, name, fund_type, state FROM funds"):
        score = _match_score(text, [(row["code"] or "").upper()], row["name"])
        if score is not None:
            found.append((score, {"type": "fund", "code": row["code"], "name": row["name"],
                                  "detail": f"{row['fund_type']}/{row['state']}"}))
    for row in store.query("SELECT scheme, group_name, COUNT(*) n FROM company_groups "
                           "GROUP BY scheme, group_name"):
        score = _match_score(text, [], row["group_name"])
        if score is not None:
            found.append((score, {"type": row["scheme"][:-1] if row["scheme"] != "indices"
                                  else "index", "code": None, "name": row["group_name"],
                                  "detail": f"{row['n']} members"}))
    for row in store.query("SELECT DISTINCT label, item_id, sector FROM statement_items"):
        score = _match_score(text, [], row["label"] or "")
        if score is not None:
            found.append((score + 1, {"type": "item", "code": row["item_id"],
                                      "name": row["label"], "detail": row["sector"]}))
    found.sort(key=lambda f: (f[0], f[1]["type"], f[1]["name"] or ""))
    return [f[1] for f in found[:limit]]
