"""One function per public KAP endpoint. See api-reference.json for evidence.

Every function takes a :class:`kapetl.client.KapClient` first. JSON endpoints
return the decoded JSON; file endpoints return ``(content_type, bytes)``
unless a ``destination`` is given.
"""

from datetime import date, timedelta

from .client import KapError, segment, unwrap_java_bytes

MEMBER_TYPES = ("IGS", "YK", "PYS", "BDK", "DK", "DCS", "KVH")
FUND_TYPES = ("BYF", "YF", "EYF", "OKS", "YYF", "VFF", "KFF", "GMF", "GSF", "PFF")
DISCLOSURE_CLASSES = ("FR", "ODA", "DUY", "DG", "CA")
STATEMENT_SECTORS = ("GENERAL", "FINANCE", "INSURANCE")
PERIODS = {1: "3 aylık", 2: "6 aylık", 3: "9 aylık", 4: "yıllık"}
COMPANY_DOC_GROUPS = {
    "FAR": "Faaliyet raporları",
    "KYUR": "Kurumsal yönetim uyum raporları",
    "SUR": "Sürdürülebilirlik raporları",
    # Codes used by the profile page; ASELSAN had no rows, meaning unconfirmed.
    "DEG": None, "KDP": None, "SYI": None, "UNV": None,
}
FUND_DOC_GROUPS = ("OTHERDUY", "YFBFDE", "YFBFDEG", "YFBFFIS", "YFBFPUE", "YFBFRODEG", "YFBFROE")
GROUP_LISTS = ("indices", "sectors", "markets")
MAX_LIST_DAYS = 91      # disclosure/list/main rejects longer ranges with HTTP 500
BY_CRITERIA_CAP = 2000  # members/byCriteria and funds/byCriteria stop at this many rows


def _dmy(day):
    return day.strftime("%d.%m.%Y")


def _iso(day):
    return day.isoformat()


# Lookup ---------------------------------------------------------------------

def member_search(client, query):
    return client.get_json(f"api/member/filter/{segment(query)}")


def search(client, keyword, scope="combined", disclosure_class=""):
    """scope: combined, market or smart."""
    return client.get_json(f"api/search/{scope}", {
        "keyword": keyword, "discClass": disclosure_class,
        "lang": client.lang, "channel": "WEB"})


def company_items(client, member_type="IGS", state="A"):
    return client.get_json(f"api/company/items/{member_type}/{state}")


def fund_founders(client, fund_type):
    return client.get_json(f"api/fund/founder/{fund_type}")


def fund_criteria(client, fund_type, state="Y"):
    """state: Y active, T liquidated."""
    return client.get_json(f"api/fund/criteria/{fund_type}/{state}")


def params(client, key):
    return client.get_json(f"api/params/{segment(key)}")


def disclosure_subjects(client, disclosure_class="ALL", company=True):
    return client.get_json(f"api/disclosure/subjects/{disclosure_class}/{'Y' if company else 'N'}")


def companies_by_sector(client, sector="GENERAL"):
    return client.get_json(f"api/analysis/companies-by-sector/{sector}")


def funds_by_sector(client, fund_type):
    return client.get_json(f"api/analysis/funds-by-sector/{fund_type}")


def statement_items(client, sector="GENERAL"):
    return client.get_json(f"api/analysis/compare-items-by-sector/{sector}")


def member_logo(client, member_oid):
    return client.get_bytes(f"api/member/logo/{segment(member_oid)}")


# Disclosures ----------------------------------------------------------------

def disclosure_list(client, start, end, member_oid=None, disclosure_types=None,
                    member_types=("IGS", "DDK"), fund_types=None):
    """Home-page list. ``start``/``end`` are dates at most 91 days apart."""
    if (end - start).days + 1 > MAX_LIST_DAYS:
        raise KapError(f"disclosure_list accepts at most {MAX_LIST_DAYS} days.")
    body = {"fromDate": _dmy(start), "toDate": _dmy(end),
            "disclosureTypes": list(disclosure_types) if disclosure_types else None,
            "mkkMemberOid": member_oid}
    if fund_types:
        body["fundTypes"] = list(fund_types)
    else:
        body["memberTypes"] = list(member_types)
    return client.get_json("api/disclosure/list/main", body)


def disclosure_list_range(client, start, end, **kwargs):
    """Yield rows from disclosure_list over any range, 91 days at a time."""
    cursor = start
    while cursor <= end:
        stop = min(end, cursor + timedelta(days=MAX_LIST_DAYS - 1))
        for row in disclosure_list(client, cursor, stop, **kwargs):
            yield row
        cursor = stop + timedelta(days=1)


def latest_disclosures(client):
    return client.get_json("api/disclosure/list/light")


def disclosures_by_criteria(client, start, end, member_type="IGS", member_oids=(),
                            disclosure_class="", subject_oids=(), **extra):
    body = {"fromDate": _iso(start), "toDate": _iso(end), "memberType": member_type,
            "mkkMemberOidList": list(member_oids), "inactiveMkkMemberOidList": [],
            "disclosureClass": disclosure_class, "subjectList": list(subject_oids),
            "isLate": "", "mainSector": "", "sector": "", "subSector": "", "marketOid": "",
            "index": "", "bdkReview": "", "bdkMemberOidList": [], "year": "", "term": "",
            "ruleType": "", "period": "", "fromSrc": False, "srcCategory": "",
            "disclosureIndexList": []}
    body.update(extra)
    return client.get_json("api/disclosure/members/byCriteria", body)


def fund_disclosures_by_criteria(client, start, end, fund_types=("BYF",), founder_oids=(),
                                 fund_oids=(), disclosure_class="", subject_oids=()):
    body = {"fromDate": _iso(start), "toDate": _iso(end), "fundTypeList": list(fund_types),
            "mkkMemberOidList": list(founder_oids), "fundOidList": list(fund_oids),
            "passiveFundOidList": [], "disclosureClass": disclosure_class, "isLate": "",
            "subjectList": list(subject_oids), "discIndex": [], "fromSrc": False,
            "srcCategory": ""}
    return client.get_json("api/disclosure/funds/byCriteria", body)


def disclosure_detail(client, disclosure_index):
    rows = client.get_json(f"api/notification/attachment-detail/{int(disclosure_index)}")
    if not rows:
        raise KapError(f"Disclosure {disclosure_index} was not found.")
    return rows[0]


def attachment(client, obj_id, destination=None):
    """Return attachment bytes, or write them to ``destination``."""
    content_type, content = client.get_bytes(f"api/file/download/{segment(obj_id)}")
    if content_type in ("text/html", "application/json"):
        raise KapError(f"KAP returned {content_type} instead of a file.")
    content = unwrap_java_bytes(content)
    if destination is None:
        return content_type, content
    with open(destination, "xb") as file:
        file.write(content)
    return content_type, len(content)


def disclosure_pdf(client, disclosure_index):
    return client.get_bytes(f"api/BildirimPdf/{int(disclosure_index)}")


def disclosure_export(client, disclosure_indexes, fmt="excel"):
    joined = "-".join(str(int(i)) for i in disclosure_indexes)
    return client.get_bytes(f"api/notification/export/{fmt}/{joined}")


def yearly_news_archive(client, member_oid, year, destination=None):
    path = f"api/batch-news/file-by-year/{segment(member_oid)}/{int(year)}"
    if destination:
        return client.download(path, destination)
    return client.get_bytes(path)


def company_document_disclosures(client, group, member_oid):
    """Profile document groups: see COMPANY_DOC_GROUPS (company mkkMemberOid)
    and FUND_DOC_GROUPS (fund objId)."""
    return client.get_json(f"api/company-detail/disclosures/{group}/{segment(member_oid)}")


def fund_disclosures_by_subject(client, fund_oid, subject_oid, date_range=365):
    """date_range: 0 today, 1 yesterday, 30, 365, or a year such as 2025."""
    return client.get_json(
        f"api/disclosure/filter/FILTERYFBF/{segment(fund_oid)}/{segment(subject_oid)}/{date_range}")


# Expected filings -----------------------------------------------------------

def expected_company(client, start, end, member_types=("IGS",), member_oids=(),
                     disclosure_class="", subject_oids=()):
    return client.get_json("api/expected-disclosure-inquiry/company", {
        "startDate": _iso(start), "endDate": _iso(end), "memberTypes": list(member_types),
        "mkkMemberOidList": list(member_oids), "disclosureClass": disclosure_class,
        "subjects": list(subject_oids), "mainSector": "", "sector": "", "subSector": "",
        "market": "", "index": "", "year": "", "term": "", "ruleType": ""})


def expected_fund(client, start, end, fund_types=("BYF",), founder_oids=(), fund_oids=(),
                  disclosure_class="", subject_oids=()):
    return client.get_json("api/expected-disclosure-inquiry/fund", {
        "startDate": _iso(start), "endDate": _iso(end), "fundTypes": list(fund_types),
        "mkkMemberOidList": list(founder_oids), "fundOidList": list(fund_oids),
        "disclosureClass": disclosure_class, "subjects": list(subject_oids)})


# Financial statements -------------------------------------------------------

def financial_report_list(client, member_oid, year, period):
    return client.get_json(
        f"api/financialTable/listCompanyExcelMembers/{segment(member_oid)}/{int(year)}/{int(period)}")


def financial_report_archive(client, member_oid, year, period, destination):
    return client.download(
        f"api/home-financial/download-file/{segment(member_oid)}/{int(year)}/{int(period)}",
        destination)


def financial_period_exists(client, year, period):
    return bool(client.get_json(f"api/financialTable/checkFileExist/{int(year)}/{int(period)}"))


def financial_period_archive(client, year, period, destination):
    """All companies' statements for one period as a ZIP (tens of MB)."""
    return client.download(f"api/financialTable/download/{int(year)}/{int(period)}", destination)


def statement_item_export(client, members, years, periods, item_ids, sector="GENERAL",
                          company_type="IGS"):
    """members: list of (mkkMemberOid, title). Returns XLSX bytes."""
    body = {"companyType": company_type,
            "mkkMemberIdList": [oid for oid, _ in members],
            "mkkMemberTitleList": [title for _, title in members],
            "yearList": [str(y) for y in years], "periodList": [str(p) for p in periods],
            "itemIdList": list(item_ids), "sectors": [sector]}
    content_type, content = client.get_bytes("api/export/compareItems", body)
    if not content.startswith(b"PK"):
        raise KapError("compareItems did not return an XLSX file.")
    return content


# Corporate actions ----------------------------------------------------------

def ca_calendar(client, year, month):
    return client.get_json(f"api/ca/allCa/{int(year)}/{int(month):02d}")


def ca_calendar_company(client, year, month, member_oid):
    return client.get_json(f"api/ca/filteredCa/{int(year)}/{int(month):02d}/{segment(member_oid)}")


# Company profile ------------------------------------------------------------

def company_item_history(client, member_oid, item_key, source="N"):
    """source: N current KAP records, Y old KAP records."""
    return client.get_json(
        f"api/company-detail/get-history/{segment(member_oid)}/{segment(item_key)}/{source}")


def governance_item_history(client, member_oid, table_key, item_id):
    return client.get_json(
        f"api/cgif/get-history/{segment(member_oid)}/{segment(table_key)}/{segment(item_id)}")


def governance_table_history(client, member_oid, table_key, flag="N"):
    return client.get_json(
        f"api/cgif/get-history/cgif-table/{segment(member_oid)}/{segment(table_key)}/{flag}")


def sustainability_item_history(client, member_oid, table_key, item_id):
    return client.get_json(
        f"api/sustainability/get-history/{segment(member_oid)}/{segment(table_key)}/{segment(item_id)}")


def profile_page(client, page, perma_link):
    """Server-rendered profile HTML: sirket-bilgileri/genel, cgif, kfif,
    sustainability, sirket-finansal-bilgileri, fon-bilgileri/genel, ..."""
    return client.get_text(f"{page}/{perma_link}")


def full_text_search_page(client, keyword, page=1):
    """Server-rendered full-text search results (disclosures and attachments)."""
    return client.get_text(f"search/{segment(keyword)}/{int(page)}")


# Lists ------------------------------------------------------------------------

def company_list_export(client, member_type="IGS", state="A", fmt="excel"):
    return client.get_bytes(f"api/company/generic/{fmt}/{member_type}/{state}")


def group_list_export(client, kind):
    """Membership lists as XLSX: kind is indices, sectors or markets."""
    if kind not in GROUP_LISTS:
        raise ValueError(f"kind must be one of {GROUP_LISTS}")
    return client.get_bytes(f"api/company/{kind}/excel")


def sector_page(client):
    """Sectors page HTML; holds the main sector / sub-sector tree."""
    return client.get_text("Sektorler")


def fund_list_export(client, fund_type="BYF", state="Y", fmt="excel"):
    return client.get_bytes(f"api/fund/generic/{fmt}/{fund_type}/{state}")


def today():
    return date.today()
