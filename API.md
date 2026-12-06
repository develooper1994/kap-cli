# KAP veri işlemleri

KAP’ın herkese açık Türkçe sitesinin kullandığı okuma istekleri. Makine okunur tam liste [api-reference.json](rust/crates/cli/api-reference.json) dosyasındadır: her kayıtta `method`, `path`, `parameters`, POST için örnek `body`, beklenen `response`, `evidence` ve `status` alanları bulunur.

Adresler `https://www.kap.org.tr` köküne göredir. `/tr/` yerine `/en/` İngilizce içerik döndürür. İstemci `Accept-Language` ve JSON gövdeli isteklerde `Content-Type: application/json` gönderir. Çerez veya oturum gerekmez.

| Durum | Anlamı |
| --- | --- |
| `verified` | 5 Aralık 2026’da örnek girdiyle çağrıldı ve yanıt incelendi. |
| `observed` | Sitenin kodunda veya ağ trafiğinde görüldü, bu turda yeniden çağrılmadı. |
| `candidate` | Yol sitenin kodunda var, parametrelerin anlamı doğrulanamadı. |

## Nasıl çıkarıldı

1. Sitenin Next.js paketlerinden biri tüm API yollarını tek bir sabit tablosunda tutuyor (62 yol). Her sabitin çağrıldığı yerden yöntem ve yol parçaları okundu.
2. POST gövdeleri, KAP sayfaları tarayıcıda açılıp formlar gönderilerek yakalandı: Detaylı Sorgulama (şirket ve fon), Beklenen Bildirimler (şirket ve fon), Finansal Tablo Kalem Sorgulama, ana sayfa sekmeleri ve Kurumsal Yönetim geçmiş düğmesi.
3. Her istek düz HTTP ile tekrar gönderildi. Durum sütunu bu sonuca göre verildi.

Kapsam dışı: `/api/log-error` (sitenin hata günlüğü) ve sayfa kaynağındaki üçüncü taraf izleme betikleri.

## Kod tabloları

| Alan | Değerler |
| --- | --- |
| Şirket türü (`memberType`) | `IGS` işlem gören, `YK` yatırım kuruluşu, `PYS` portföy yönetim, `BDK` bağımsız denetim, `DK` diğer, `DCS` derecelendirme, `KVH` kripto varlık hizmet sağlayıcı, `DDK` ana sayfa akışında `IGS` ile birlikte |
| Üyelik durumu | `A` aktif, `P` pasif |
| Fon türü | `BYF`, `YF`, `EYF`, `OKS`, `YYF`, `VFF`, `KFF`, `GMF`, `GSF`, `PFF` ([`params/DS_FUNDS_TYPES`](https://www.kap.org.tr/tr/api/params/DS_FUNDS_TYPES)) |
| Fon durumu (`fund/criteria`) | `Y` aktif, `T` tasfiye |
| Bildirim sınıfı | `FR` finansal rapor, `ODA` özel durum, `DUY` düzenleyici kurum, `DG` diğer, `CA` hak kullanımı |
| Konu listesi ikinci parça | `Y` şirket konuları, `N` fon konuları |
| Finansal dönem | `1` 3 aylık, `2` 6 aylık, `3` 9 aylık, `4` yıllık. Yıllar 2009’dan başlar. |
| Kalem sektörü | `GENERAL`, `FINANCE`, `INSURANCE` |

Tarih biçimi isteğe göre değişir: `disclosure/list/main` `GG.AA.YYYY`, `byCriteria` ve beklenen bildirim istekleri `YYYY-AA-GG` ister. `attachment-detail` yanıtındaki `publishDate` `YYYY.AA.GG SS:DD:ss` biçimindedir.

## Sınırlar

| İstek | Sınır |
| --- | --- |
| `disclosure/list/main` | Tarih aralığı en çok 91 gün (uçlar dahil). Daha uzun aralık HTTP 500 döndürür. Satır sınırı görülmedi. `memberTypes` tüm şirket türlerini birlikte alabilir. |
| `members/byCriteria`, `funds/byCriteria` | Yanıt 2.000 satırda kesilir. Tam 2.000 satır gelirse aralığı bölün. |
| `expected-disclosure-inquiry/company` | Her istekte tek şirket türü gönderin. Birden çok tür boş liste döndürdü. |
| `financialTable/download` | Bir dönemin tüm şirketleri tek ZIP’te: 2026/3 için 24,5 MB, 664 XLS. |
| Genel | HTTP 500 geçersiz girdi için de kullanılır; yeniden denemek işe yaramaz. 429 ve 502–504 geçicidir. |

## İşlemler

| Grup | İşlem | İstek |
| --- | --- | --- |
| Arama | Şirket bul | `GET /tr/api/member/filter/{sorgu}` |
| | Genel arama | `POST /tr/api/search/{combined,market,smart}` gövde `{"keyword","discClass","lang","channel":"WEB"}` |
| | Şirket listesi ve kimlik bilgileri | `GET /tr/api/company/items/{memberType}/{A,P}` |
| | Fon kurucuları ve fonlar | `GET /tr/api/fund/founder/{fonTürü}`, `GET /tr/api/fund/criteria/{fonTürü}/{Y,T}` |
| | Bildirim konuları | `GET /tr/api/disclosure/subjects/{sınıf}/{Y,N}` |
| | Sektöre göre şirket ve fonlar | `GET /tr/api/analysis/companies-by-sector/{sektör}`, `.../funds-by-sector/{fonTürü}` |
| Bildirimler | Tarih aralığı ve şirket | `POST /tr/api/disclosure/list/main` |
| | Ayrıntılı sorgu | `POST /tr/api/disclosure/members/byCriteria`, `POST /tr/api/disclosure/funds/byCriteria` |
| | Son bildirimler | `GET /tr/api/disclosure/list/light` |
| | Detay, gövde ve ekler | `GET /tr/api/notification/attachment-detail/{disclosureIndex}` |
| | Ek indirme | `GET /tr/api/file/download/{objId}` |
| | Şirket profilindeki belge listeleri | `GET /tr/api/company-detail/disclosures/{grup}/{mkkMemberOid}` (`FAR` faaliyet raporu, `KYUR` kurumsal yönetim, `SUR` sürdürülebilirlik) |
| | Fonun konuya göre bildirimleri | `GET /tr/api/disclosure/filter/FILTERYFBF/{fundOid}/{subjectOid}/{0,1,30,365,yıl}` |
| | Tam metin arama sayfası | `GET /tr/search/{sorgu}/{sayfa}` (HTML; sonuçlar RSC yükünde) |
| | PDF, Word, Excel çıktısı | `GET /tr/api/BildirimPdf/{index}`, `GET /tr/api/notification/export/{word,excel}/{index[-index…]}` |
| | Yıllık bildirim arşivi | `GET /tr/api/batch-news/file-by-year/{mkkMemberOid}/{yıl}` |
| Beklenen | Şirket ve fon | `POST /tr/api/expected-disclosure-inquiry/{company,fund}` |
| Finansal | Dönem raporunu bul | `GET /tr/api/financialTable/listCompanyExcelMembers/{mkkMemberOid}/{yıl}/{dönem}` |
| | Şirketin dönem arşivi (XLS ve PDF) | `GET /tr/api/home-financial/download-file/{mkkMemberOid}/{yıl}/{dönem}` |
| | Tüm şirketlerin dönem arşivi | `GET /tr/api/financialTable/checkFileExist/{yıl}/{dönem}`, `GET /tr/api/financialTable/download/{yıl}/{dönem}` |
| | Kalem listesi | `GET /tr/api/analysis/compare-items-by-sector/{sektör}` |
| | Kalem değerleri (XLSX) | `POST /tr/api/export/compareItems` |
| Hak kullanımı | Aylık takvim | `GET /tr/api/ca/allCa/{yıl}/{ay}`, `GET /tr/api/ca/filteredCa/{yıl}/{ay}/{mkkMemberOid}` |
| Şirket profili | Genel bilgi geçmişi | `GET /tr/api/company-detail/get-history/{mkkMemberOid}/{itemKey}/{N,Y}` |
| | Kurumsal yönetim geçmişi | `GET /tr/api/cgif/get-history/{mkkMemberOid}/{tablo}/{kalem}`, tablo için `.../cgif-table/{mkkMemberOid}/{tablo}/N` |
| | Sürdürülebilirlik geçmişi | `GET /tr/api/sustainability/get-history/{mkkMemberOid}/{tablo}/{kalem}` |
| Listeler | Şirket, endeks, sektör, pazar, fon listesi dosyaları | `GET /tr/api/company/generic/...`, `/tr/api/company/{indices,sectors,markets}/...`, `/tr/api/fund/generic/...` |

Gövde örnekleri ve yanıt alanları için [api-reference.json](rust/crates/cli/api-reference.json).

## Finansal analiz için birleştirme

1. Şirketi `member/filter` veya `company/items/IGS/A` ile bulun. Sonraki isteklerde `mkkMemberOid` kullanılır. Borsa kodu, profil numarası ve `kapMemberOid` farklı alanlardır.
2. Karşılaştırmalı kalemler için `compare-items-by-sector` ile kalem kimliklerini alın, ardından `export/compareItems` ile birden çok şirket, yıl, dönem ve kalemi tek XLSX’te indirin. Dosya her satırda kaynak bildirim numarasını, yayın zamanını, konsolidasyonu ve ölçeği (ör. `1000TL`) verir. Değerler o dönemin son tablosundaki cari dönem sütunudur; sonraki dönemlerde önceki döneme yapılan düzeltmeleri içermez.
3. Tablonun tamamı gerektiğinde `listCompanyExcelMembers` ile raporun `disclosureIndex` değerini bulun, `home-financial/download-file` ile XLS ve PDF arşivini indirin. Tüm piyasa için `financialTable/download` dönemin tüm şirketlerini tek ZIP’te verir.
4. Aynı dönem için düzeltme yayımlanabilir. Sonuçla birlikte kaynak `disclosureIndex` ve yayın zamanını saklayın.
5. Beklenen bildirimlerin tarih aralığı yayımlama penceresidir. Gerçek yayımlanma zamanı için yayımlanmış bildirime bakın.
6. Hak kullanımında hak kullanım tarihi ve ödeme tarihi ayrı alanlardır. Geçmiş aylarda takvim boş dönebilir; tarihleri ilgili bildirimden okuyun.

Örnek: ULUFA, 2025 yıllık, `ifrs-full_Assets`. `export/compareItems` 16.734.297 bin TL döndürdü; bu değer [1550705 numaralı yıllık raporla](https://www.kap.org.tr/tr/Bildirim/1550705) aynıdır.

Bkz. [örnek girdiler ve test sonuçları](PILOT.md) ve [site kapsamı](KAPSAM.md).

## Çözülemeyenler

- `company-detail/sgbf-data/{a}/{b}/{c}`: sitenin kodunda çağrı yeri var, denenen argümanlar boş liste veya HTTP 500 döndürdü.
- `yfbf/get-old-history`: yalnızca sabit tablosunda var, yüklenen paketlerde çağrı yeri yok.

Bu ikisi dışında kalan tüm akışlar [kapetl](README.md#etl-kapetl) paketinde tarayıcısız çalışır.

## MKK Veri Yayın Servisi

MKK’nın abonelikli REST API duyurusunda 11 işlem adı yer alıyor. Bildirim için `disclosures`, `disclosureDetail`, `downloadAttachment`, `lastDisclosureIndex` ve `blockedDisclosures`; şirket ve fon için `members`, `memberDetail`, `funds`, `fundDetail` ve `memberSecurities`; hak kullanımında `caEventStatus`. MKK entegrasyon için Borsa İstanbul veri dağıtım sözleşmesi, IP yetkilendirmesi ve API anahtarı belirtiyor. Duyuru bu işlemlerin URL ve parametre sözleşmesini vermiyor. Yüksek hacimli veya ticari kullanım için bu servis önerilir. [MKK entegrasyon duyurusu](https://www.kap.org.tr/tr/api/about/content-file/8a019492945fbe080194b26d8bed4873)
