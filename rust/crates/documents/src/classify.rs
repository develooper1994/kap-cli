//! Report type classification from title, subject and file name.

use std::sync::LazyLock;

use crate::text::fold;

/// One well-known KAP report type.
#[derive(Debug, Clone)]
pub struct ReportType {
    /// Stable identifier, e.g. `audit_report`.
    pub key: &'static str,
    /// Turkish display label.
    pub label: &'static str,
    /// Folded (see [`fold`]) substrings that identify the type.
    pub patterns: Vec<String>,
}

fn kind(key: &'static str, label: &'static str, patterns: &[&str]) -> ReportType {
    ReportType {
        key,
        label,
        patterns: patterns.iter().map(|p| fold(p)).collect(),
    }
}

/// Report types, specific ones first and generic ones last (order decides ties).
pub static REPORT_TYPES: LazyLock<Vec<ReportType>> = LazyLock::new(|| {
    vec![
        kind(
            "responsibility_statement",
            "Sorumluluk Beyanı",
            &["Sorumluluk Beyanı"],
        ),
        kind(
            "audit_report",
            "Bağımsız Denetim Raporu",
            &["Bağımsız Denetim Raporu", "Denetçi Raporu"],
        ),
        kind(
            "portfolio_distribution",
            "Portföy Dağılım Raporu",
            &["Portföy Dağılım Raporu"],
        ),
        kind("weekly_report", "Haftalık Rapor", &["Haftalık Rapor"]),
        kind(
            "dividend",
            "Kâr Payı Dağıtım",
            &[
                "Kar Payı Dağıtım",
                "Kâr Payı Dağıtım",
                "Kar Payı",
                "Temettü",
            ],
        ),
        kind(
            "capital_change",
            "Sermaye Değişikliği",
            &[
                "Sermaye Artırımı",
                "Sermaye Azaltımı",
                "Bedelsiz",
                "Bedelli",
            ],
        ),
        kind(
            "prospectus",
            "İzahname / İhraç Belgesi",
            &["İzahname", "İhraç Belgesi"],
        ),
        kind(
            "fund_info",
            "Fon Bilgi Formu",
            &["Yatırımcı Bilgi Formu", "Fon Bilgi Formu", "İçtüzük"],
        ),
        kind(
            "governance",
            "Kurumsal Yönetim",
            &["Kurumsal Yönetim Uyum", "Kurumsal Yönetim Bilgi Formu"],
        ),
        kind(
            "sustainability",
            "Sürdürülebilirlik",
            &["Sürdürülebilirlik"],
        ),
        kind("rating", "Derecelendirme", &["Derecelendirme"]),
        kind(
            "company_info_form",
            "Şirket Genel Bilgi Formu",
            &["Şirket Genel Bilgi Formu"],
        ),
        kind(
            "general_assembly",
            "Genel Kurul",
            &[
                "Genel Kurul",
                "Hazır Bulunanlar",
                "Toplantı Tutanağı",
                "Gündem",
            ],
        ),
        kind(
            "investor_presentation",
            "Yatırımcı Sunumu",
            &["Yatırımcı Sunumu", "Sunum"],
        ),
        kind(
            "material_event",
            "Özel Durum Açıklaması",
            &["Özel Durum Açıklaması"],
        ),
        kind("activity_report", "Faaliyet Raporu", &["Faaliyet Raporu"]),
        kind(
            "financial_report",
            "Finansal Rapor",
            &["Finansal Rapor", "Finansal Tablo"],
        ),
    ]
});

/// First matching [`REPORT_TYPES`] key for these labels, else `"other"`.
pub fn classify_report(
    title: Option<&str>,
    subject: Option<&str>,
    file_name: Option<&str>,
) -> &'static str {
    let joined: Vec<&str> = [title, subject, file_name]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    let haystack = fold(&joined.join(" "));
    REPORT_TYPES
        .iter()
        .find(|r| r.patterns.iter().any(|p| haystack.contains(p.as_str())))
        .map_or("other", |r| r.key)
}
