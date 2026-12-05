# KAP veri işlemleri

Katalog KAP’ın herkese açık Türkçe web arayüzünde veri okuyan işlemleri kapsar. Adresler `https://www.kap.org.tr` köküne göredir. JSON kayıtlarında `method` istek yöntemini, `path` yol şablonunu, `parameters` bilinen girdileri, `response` beklenen yanıtı ve `evidence` kaynağı gösterir.

| Durum | Anlamı |
| --- | --- |
| `verified` | İstek kontrollü bir örnekle çalıştırıldı ve yanıt incelendi. |
| `observed` | İstek arayüz trafiğinde, arayüzün yayımladığı bağlantıda veya depodaki bir yakalamada görüldü. |
| `candidate` | Uç veya istek sözleşmesi için ilk kanıt var. Uygulamaya almadan önce doğrulama gerekiyor. |

## Finansal analiz için birleştirme

1. Şirket aramasından `mkkMemberOid` alın. Borsa kodu ve sayısal profil kodu farklı alanlardır.
2. Finansal raporları şirket, yıl ve dönem ile bulun. Rapora ait `disclosureIndex` üzerinden bildirim zamanını ve varsa ekleri alın. Aynı dönem için düzeltme yayımlanabileceğinden kaynak bildirimi ve yayın zamanını sonuçla birlikte saklayın.
3. `objId` ile belgeyi indirin. Dönem arşivi birden çok dosya içerebilir. Tabloları birleştirirken para birimi, ölçek ve konsolidasyon kapsamını rapordan okuyun.
4. Beklenen bildirimlerin tarih aralığı planlanan yayımlama penceresidir. Gerçek yayımlanma zamanı için yayımlanmış bildirimi kullanın.
5. Hak kullanımında hak kullanım tarihi ve ödeme tarihi ayrı alanlardır. Tarihsel takvim boş dönerse ilgili bildirime bakın.

Bkz. [örnek girdiler ve test sonuçları](PILOT.md) ve [site kapsamı](KAPSAM.md).

## MKK Veri Yayın Servisi

MKK’nın abonelikli REST API duyurusunda 11 işlem adı yer alıyor. Bildirim için `disclosures`, `disclosureDetail`, `downloadAttachment`, `lastDisclosureIndex` ve `blockedDisclosures`; şirket ve fon için `members`, `memberDetail`, `funds`, `fundDetail` ve `memberSecurities`; hak kullanımında `caEventStatus`. MKK entegrasyon için Borsa İstanbul veri dağıtım sözleşmesi, IP yetkilendirmesi ve API anahtarı belirtiyor. Duyuru bu işlemlerin URL ve parametre sözleşmesini vermiyor. [MKK entegrasyon duyurusu](https://www.kap.org.tr/tr/api/about/content-file/8a019492945fbe080194b26d8bed4873)
