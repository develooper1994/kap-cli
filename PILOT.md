# Bir şirket bildirimini baştan sona izleme

5 Aralık 2026 tarihinde Türkçe KAP arayüzünde ve herkese açık okuma istekleriyle yapılan kontroller.

| Adım | Girdi | Gözlem |
| --- | --- | --- |
| Şirketi seç | Üye aramasına `ASELSAN` yaz | Şirketin sayısal profil kodu `866`, liste filtresinde kullanılan `mkkMemberOid` ise `4028e4a1413b7ef401413bc2251e0047`. |
| Arayüzden listele | Detaylı Sorgulama → ASELSAN → başlangıç ve bitiş 04.05.2026 | Tek satır. Kod `ASELS`, tip ÖDA, saat 18:14. Konu “Genel Kurul İşlemlerine İlişkin Bildirim”. |
| Ana sayfa listesini oku | `POST /tr/api/disclosure/list/main`, ASELSAN, 26.04.2026–11.05.2026 | JSON dizisinde 6 satır. İlk satırın `disclosureBasic.disclosureIndex` değeri `1600707`. Bu kontrol daha geniş bir tarih aralığı kullanır. |
| Detayı aç | Sonuç satırına tıkla | Detay URL’sinin son bileşeni `1600707`. Gönderim zamanı 04.05.2026 18:14:33, ek sayısı 2. |
| Eki seç | Türkçe bilgilendirme dokümanı | Dosya kimliği `4028328c9d7b22d3019df32754b0107d`. Belge 34 sayfalık PDF. İngilizce ekin kimliği `4028328c9d7b22d3019df3275497107c`. Detay ekranındaki bildirim dışa aktarma seçenekleri ayrı işlemlerdir. |

[Detaylı Sorgulama](https://www.kap.org.tr/tr/bildirim-sorgu) · [Bildirim](https://www.kap.org.tr/tr/Bildirim/1600707) · [Türkçe PDF](https://www.kap.org.tr/tr/api/file/download/4028328c9d7b22d3019df32754b0107d)

İki ekin HTTP yanıtı `application/pdf` idi. Ham baytlar 27 baytlık Java ilkel bayt dizisi başlığıyla başlıyordu. CLI başlığı ve kayıtlı uzunluğu kontrol ederek dosya içeriğini çıkardı. Her iki dosya `%PDF-` ile başlayıp `%%EOF` ile bitti.

| Ek | Çıkarılan PDF (bayt) | SHA-256 |
| --- | ---: | --- |
| Türkçe | 1.677.891 | `0e9d0b80445a1b3af981652e17ebdf0d05bd922a77a6e389af060e51e5834ed6` |
| İngilizce | 1.773.985 | `d8ea32fe6fd29c689ebd4b0920f136ff881fc3f676abd09700dc630965c46b1c` |

04.05.2026 günü CLI ile tek başına sorgulandığında tarayıcıdaki tek kayıt (`1600707`) döndü. ASELSAN için tarayıcıda 03.05.2026 sorgusu “Bildirim bulunamadı” gösterdi. CLI’da 26.04.2026 sorgusu boş dizi döndürdü. `1599128` için CLI ve web ekranında ek sayısı sıfırdı. Ters tarih aralığı yerelde reddedildi. Olmayan bildirim örneğinde sunucunun HTTP 500 yanıtı hata olarak iletildi.

## İsteklerle ekran arasındaki ilişki

- Üye arama sonucu birden çok kuruluş içerebilir. Kullanıcıya seçenekleri göstermek için `title`, sonraki sorgu için seçilen satırdaki `mkkMemberOid` kullanılır. [İstek ayrıntıları](API.md)
- Ana sayfanın şirket ve fon sekmeleri aynı liste adresine JSON gönderir. Şirket isteğinde `memberTypes`, fon isteğinde `fundTypes` var ve tarihler `GG.AA.YYYY` biçiminde. Detaylı Sorgulama ve Beklenen Bildirimler istekleri farklı alan adları ve `YYYY-AA-GG` kullanıyor. Gövde örnekleri [api-reference.json](rust/crates/cli/api-reference.json) dosyasında.
- `disclosureIndex` kullanıcıya açılan bildirim sayfasını tanımlar. İki dildeki eklerin ayrı dosya kimlikleri vardır. Aynı ek detay sayfasında iki yerde gösterilebildiği için bağlantılar dosya kimliğine göre tekilleştirilebilir. `1599128` numaralı kayıtta ise KAP açıkça sıfır ek gösteriyor. [İki ekli bildirim](https://www.kap.org.tr/tr/Bildirim/1600707) · [Eksiz bildirim](https://www.kap.org.tr/tr/Bildirim/1599128)

## api-anything deneyi

Katalogda `kap.org.tr` sorgusu eşleşme döndürmedi. Bildirim detayı için `1600707`, `1599128` ve `1598323` ile öğrenme denendi. İlk gezinme zaman aşımına uğradı. Adresler doğrulandıktan sonraki denemede araç HTML belgesini ve menü isteklerini ayırt etti, fakat bildirim alanlarını otomatik seçemedi. Araç bu işlem için kullanılabilir bir tarif üretmedi. Bu nedenle yalnızca sayfanın yüklenmesi başarı ölçütü olarak alınmıyor.

Üye filtresi için öğrenilen `findCompany(query) -> title, mkkMemberOid` işlemi başarılı oldu. Örnekler `ASELSAN` ve `THYAO`, bağımsız doğrulama girdisi `AKBNK` idi. Çerezsiz tekrar geçti. Daha sonra `TUPRS` ile yalnızca HTTP kullanarak yapılan çağrı TÜPRAŞ ve `4028e4a140f2ed720140f37f139c01bc` döndürdü. API çağrısının yerel adı `kap.findCompany`; araç işlem tarifini paylaşılan kataloğa `kap-org-tr` altında aday olarak gönderdi.

Tekrar kullanımda `call_operation` için `site=kap`, `op=findCompany`, `args={"query":"TUPRS"}` ve `maxTier=1` yeterlidir. Böylece şirketi seçmek için modele yalnızca iki alan gelir. Bu deneyde token sayısı ölçülmedi.

## Aynı yöntemle sınanan diğer akışlar

| İşlem | Tarayıcı veya HTTP kontrolü | Sonuç |
| --- | --- | --- |
| Beklenen şirket bildirimi | Beklenen Bildirimler → ASELSAN → Önümüzdeki 1 yıl. 05.12.2026–05.12.2027 aralığıyla `POST /tr/api/expected-disclosure-inquiry/company` | Tarayıcı ve HTTP yanıtında 15 satır. İlkinde 2026 yıllık finansal rapor için 01.01.2027–11.03.2027 aralığı var. HTTP yanıtında `ruleOid` bulunuyor. Tarayıcıdaki satırda yayımlanmış bir bildirim bağlantısı gözlenmedi. [Sorgu](https://www.kap.org.tr/tr/beklenen-bildirim-sorgu) |
| Yayımlanmış fon bildirimi | Detaylı Sorgulama → Fon Bildirimi → Borsa Yatırım Fonları → GLDTR → 05.11.2026–05.12.2026 | Bir sonuç. Kasım portföy dağılım raporunun gönderim zamanı 01.12.2026 10:37:58. `FGA_2026.11.pdf` bağlantısı iki sayfalık, Kasım 2026 başlıklı PDF’yi açtı. [Bildirim 1704209](https://www.kap.org.tr/tr/Bildirim/1704209) · [Ek](https://www.kap.org.tr/tr/api/file/download/4028328ca1fcb99301a2308490567e28) |
| Ana sayfa şirket akışı | Şirket Bildirimleri → Dün → Ara. 04.12.2026 sonuçları | 50, 150 ve 250 satır seçeneklerinin her biri tarayıcıda seçilen sayıyı gösterdi. İlk 50 satırdan sonra “Daha Fazla Göster (+50)” ile 100 satıra ulaşıldı. Bu kontrolde tarayıcıdaki satırlar sayıldı. [KAP ana sayfası](https://www.kap.org.tr/tr) |
| Bildirim ve ek araması | ASELSAN’ın Türkçe PDF ekindeki “İtibariyle Ortaklık Yapısını Yansıtan Toplam Pay Sayısı” ifadesiyle arama | İlk sayfa 31.069 sonuç ve kısmi eşleşme parçaları gösterdi. Bilinen `1600707` bildirimi bu sayfada doğrulanamadı. [Arama](https://www.kap.org.tr/tr/search/%C4%B0tibariyle%20Ortakl%C4%B1k%20Yap%C4%B1s%C4%B1n%C4%B1%20Yans%C4%B1tan%20Toplam%20Pay%20Say%C4%B1s%C4%B1/1) |
| Aktif yatırım kuruluşları | `GET /tr/api/company/items/YK/A` | HTTP 200, 129 kayıt. Örnek alanlar `kapMemberOid`, `kapMemberType`, `kapMemberState`. |
| Finansal rapor konuları | `GET /tr/api/disclosure/subjects/FR/Y` | HTTP 200, 5 kayıt. Alanlar `disclosureClass`, `subject`, `subjectOid`. |
| Finansal tablo kalemi | Kalem Sorgulama → ASELSAN → 2025 → Yıllık → Toplam Varlıklar → İndir. Tarayıcıda yakalanan `POST /tr/api/export/compareItems` isteği HTTP ile ULUFA için tekrarlandı | XLSX döndü. ULUFA 2025 yıllık Toplam Varlıklar 16.734.297 bin TL, [1550705 numaralı yıllık raporla](https://www.kap.org.tr/tr/Bildirim/1550705) aynı. ASELSAN 431.587.329 bin TL, kaynak bildirim 1561039. |
| Kılavuz ve menü | `GET /tr/api/home-data/guidelines`, `GET /tr/api/menu/about-pdp` | HTTP 200. Sırasıyla 1 ve 6 üst düzey kayıt. Her iki yanıtta da `menuTitle` ve `menuUrl` görüldü. |

## Açık kalanlar

- Tam metin aramasında kısmi eşleşmeler görüldü. Yalnızca ekte bulunan bir ifadenin beklenen bildirimi döndürdüğü henüz doğrulanamadı.
- Hak kullanımı takviminde tarihsel ULUFA örneği bugün boş dizi döndürüyor. Karşılaştırma ayrıntıları [kapsam haritasında](KAPSAM.md). Tarihsel kapsama ilişkin bir garanti çıkarılamadı.
- Eski cURL kayıtları (`Anasayfa`, `Bildirim`, `Bilgi Sorguları`, `js`) kaldırıldı; içerikleri [API.md](API.md) ve [api-reference.json](rust/crates/cli/api-reference.json) ile değiştirildi. Bazıları çerez ve istemci IP bilgisi içeriyordu ve git geçmişinde hâlâ duruyor.
- `company-detail/disclosures/{grup}/{mkkMemberOid}` doğrulandı (ASELSAN `FAR` 72 satır). `cgif-table`, sürdürülebilirlik geçmişi ve `FILTERYFBF` yol biçimleri sitenin kodundan çözüldü (`observed`). `sgbf-data` ve `yfbf/get-old-history` hâlâ `candidate`.

## ETL canlı denemesi (5 Aralık 2026)

`kapetl` (o zamanki Python sürümü) ile boş bir veritabanına: `reference` 49 istekte 1.537 şirket, 4.534 fon, 262 konu ve 103 kalem; `disclosures --days 5` 3.015 bildirim; `details --limit 30` 30 metin ve 14 ek; `expected` 22 şirket ve 1.537 fon penceresi; `ca` 51 olay yükledi. `statements --year 2026 --period 3` pazar ZIP’ini (24,5 MB) indirip 664 tabloyu yaklaşık 1,7 milyon satır olarak 2 dk 45 sn’de yükledi. `items` ASELSAN 2025 yıllık toplam varlıkları 431.587.329 bin TL verdi; aynı değer ASELS XLS tablosunun cari dönem sütunundadır.
