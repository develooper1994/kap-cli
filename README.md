# kap-cli
Data collector from kap website

## Kullanım

`kap.py` KAP’ın herkese açık web arayüzünden şirket arar, tarih aralığındaki bildirimleri listeler ve seçilen bildirimin eklerini indirir. Python 3.8 veya üzeri ve standart kütüphane yeterlidir. Komutlar UTF-8 JSON üretir.

```console
python kap.py search ASELSAN
python kap.py list 4028e4a1413b7ef401413bc2251e0047 2026-05-04 2026-05-04
python kap.py detail 1600707
python kap.py detail 1600707 --body
python kap.py attachment 4028328c9d7b22d3019df32754b0107d aselsan-tr.pdf
```

`list` için arama sonucundaki `mkkMemberOid`, `detail` için listedeki `disclosureIndex` kullanılır. Varsayılan detay çıktısı özet ve ek bağlantılarını içerir. Bildirimin tam metni gerektiğinde `--body` eklenir.

`attachment` için ekin `objId` değerini ve yeni dosyanın yolunu verin. Mevcut bir dosya seçilirse komut hata döndürür. Çevrimdışı testler için depo kökünde `python -m unittest -v` çalıştırın.

## ETL (kapetl)

`kapetl` KAP verisini tarayıcı, çerez girişi veya anahtar olmadan çekip tek bir SQLite dosyasına yükler. Python 3.8+ ve standart kütüphane yeterlidir; sunucuda, CI’da veya zamanlanmış görevde çalışır. Şirket, fon, endeks, sektör, dönem ve kalem **kod veya adla** verilir; KAP’ın iç numaralarını bilmek gerekmez. Belirsiz bir ad yazılırsa adaylar listelenir.

### Çevrimdışı veritabanı

```console
python -m kapetl build --since 2020-01-01            # oluştur: başvuru, bildirimler, 2020'den bugüne tüm finansal tablolar
python -m kapetl build --since 2015-01-01            # daha eski tarihleri ekle (yalnızca eksik aralık indirilir)
python -m kapetl update                              # güncelle: yeni bildirimler, metinler, yeni tablolar, takvimler
python -m kapetl status                              # neler yüklü, su seviyeleri, son çalışmalar
python -m kapetl check                               # KAP çağrıları hâlâ aynı mı (site değişikliği denetimi)
```

`build` kesilip yeniden çalıştırılabilir; biten pazar arşivleri ve kapsanan tarihler atlanır. Okuma komutları (`find`, `company`, `financials`, `news`, `calendar`, `search`, `sql`) ağa çıkmaz. Veritabanı yolu `--db` veya `KAPETL_DB` ile verilir (varsayılan `kap.sqlite`).

### Okuma

```console
python -m kapetl find "türk hava"                    # şirket, fon, endeks, sektör, kalem ara
python -m kapetl company aselsan                     # özet: endeksler, sektör, pazar, yüklü dönemler
python -m kapetl financials ASELS --period yıllık --table bilanço,gelir
python -m kapetl news "iş bankası" --days 30 --class "özel durum"
python -m kapetl calendar --days 14                  # beklenen bildirimler ve hak kullanımları
python -m kapetl search "temettü"                    # bildirim metinlerinde tam metin arama
python -m kapetl sql "SELECT stock_code, title, listing, main_sectors FROM v_companies WHERE listing = 'traded'"
```

### Tek tek işler

```console
python -m kapetl statements --company "koç holding,THYAO" --year "son 3" --period yıllık
python -m kapetl statements --index "BIST 30" --year 2025 --period "9 aylık"
python -m kapetl statements --year 2025 --period tümü                  # tüm piyasanın arşivi
python -m kapetl items --sector imalat --year 2021-2025 --item "Toplam Varlıklar,Hasılat"
python -m kapetl items --listing "işlem görmeyen" --year 2025 --template FINANCE
python -m kapetl details --company ASELS --class "finansal rapor"
python -m kapetl attachments --ext pdf --dir kap_files
```

Dönem sözcükleri: `3 aylık`, `6 aylık`, `9 aylık`, `yıllık`, `tümü` (ayrıca `q1`–`q4`). Yıllar: `2025`, `2021-2025`, `son 3`. Bildirim sınıfları: `finansal rapor`, `özel durum`, `düzenleyici kurum`, `diğer`, `hak kullanımı`.

### Tablolar

| Tablo | İçerik |
| --- | --- |
| `companies`, `v_companies` | Şirketler. `v_companies.listing`: `traded` (payları işlem görüyor), `not_traded` (aktif ama payları işlem görmüyor: aracı kurum, yalnız borçlanma aracı ihraççısı vb.), `inactive`. Ana ve alt sektörler de buradadır. |
| `memberships` | Bir şirketin tüm KAP üyelikleri (ör. işlem gören `IGS` ve eski `IGMS` kaydı). |
| `funds`, `company_groups`, `sector_tree`, `subjects`, `statement_items` | Fonlar; endeks, sektör ve pazar üyelikleri; ana/alt sektör ağacı; bildirim konuları; XBRL kalem listeleri. |
| `disclosures`, `disclosure_bodies`, `attachments`, `disclosure_search` | Bildirimler, metinleri, ekleri ve FTS5 dizini. |
| `statements`, `statement_values`, `v_statement_lines`, `v_latest_statements` | Finansal tabloların tüm satırları: tablo türü, satır, dipnot, sütun, `is_current`, değer. Ölçek `statements.scale` sütunundadır. |
| `item_values` | `compareItems` ile çekilen XBRL kalemleri. |
| `expected_filings`, `ca_events` | Beklenen bildirim pencereleri, hak kullanım takvimi. |
| `etl_state`, `etl_runs` | Su seviyeleri ve çalışma günlüğü. |

İşlem görmeyen şirketlerin de KAP’a finansal tablo gönderenleri (aracı kurumlar, borçlanma aracı ihraççıları vb.) aynı tablolara yüklenir; `v_companies.listing` ile ayrılır.

### Ek dosyalar ve rapor türleri

```console
python -m kapetl attachments --ext pdf,xlsx --dir kap_files --limit 200   # ekleri indir
python -m kapetl documents                    # çevrimdışı çözümle
python -m kapetl documents --ocr              # taranmış PDF ve resimleri OCR ile oku (tesseract + pdftoppm)
python -m kapetl sql "SELECT report_type, needs_ocr, fields FROM documents"
```

`documents` her eki yapay zekâdan önce kurallarla işler:

- Dosya türünü içeriğinden tanır: PDF, resim, XLSX, HTML tabanlı XLS, DOCX, ZIP.
- PDF’in metin katmanı olup olmadığını ve sayfaların resim olup olmadığını bulur, metni çıkarır.
- Metni okunamayan, yalnızca resimden oluşan dosyaları `needs_ocr` ile işaretler.
- Bildirim başlığı ve dosya adından rapor türünü belirler. Faaliyet raporu, denetim raporu, kâr payı, genel kurul, portföy dağılım raporu, izahname gibi 17 tür tanınır.
- Bilinen türlerden alan çıkarır: denetim görüşü, pay başına brüt/net kâr payı ve ödeme tarihi, genel kurul tarihi ve türü, portföy dağılım yüzdeleri.

Ek metinleri tam metin aramaya eklenir. OCR için `tesseract` (Türkçe dil paketiyle) ve `pdftoppm` (poppler) kurulu olmalıdır; yoksa dosya işaretli kalır. `pypdf` kuruluysa PDF metni onunla, değilse standart kütüphaneyle çıkarılır.

### Erişim, WAF ve site değişiklikleri

KAP yalnızca HTTPS ile çalışır (HTTP 302 ile yönlenir; TLS 1.2/1.3). Önünde bir yük dengeleyici ve bot koruması bulunuyor (çerezlerden anlaşılıyor). Yoğun şirket bazlı indirmelerde KAP HTTP 429 döndürdü. `kapetl` bu yüzden:

- İstekleri aralıklı gönderir (varsayılan 0,5 sn; şirket arşivlerinden önce ek 2 sn). Çerezleri tarayıcı gibi saklar. Kendini açıkça tanıtan bir User-Agent kullanır.
- 429 ve 5xx’te artan sürelerle bekler, `Retry-After` başlığına uyar. 403, 429 veya JSON yerine HTML sayfa gelirse açık bir uyarıyla durur. Aynı komut daha sonra kaldığı yerden devam eder.
- Paralel çalıştırılmamalı. Toplu kurulumda `--interval 1` veya daha yüksek bir değer önerilir.

`check` her gün çalıştırılabilir. Kullanılan her çağrıyı bilinen bir girdiyle dener ve yanıtın alanlarını doğrular. `--bundle` sitenin betiklerindeki API yollarını [api-reference.json](api-reference.json) ile karşılaştırır. Bir denetim `changed` verirse ilgili çağrı ve alan raporda yazar; düzeltme o noktadan yapılır (gerekirse bir yapay zekâ ajanı [skill](.claude/skills/kap-analysis/SKILL.md) ve bu raporla).

Zamanlanmış görev örneği (cron):

```console
15 19 * * 1-5  cd /srv/kap && python -m kapetl --quiet update && python -m kapetl --quiet check
```

KAP piyasa fiyatı yayımlamaz; fiyata dayalı oranlar için ayrı bir kaynak (ör. TEFAS için [tefas-cli](https://github.com/develooper1994/tefas-cli)) gerekir. Derin temel analiz bu deponun kapsamı dışındadır; `kapetl` veriyi sade ve doğru biçimde sağlar.

Yapay zekâ ajanları için analiz kuralları ve örnek sorgular [.claude/skills/kap-analysis/SKILL.md](.claude/skills/kap-analysis/SKILL.md) dosyasındadır (ölçek, kümülatif dönemler, düzeltmeler, sektör şablonları).

## İnceleme kayıtları

- [API başvurusu](API.md) ve [api-reference.json](api-reference.json) sitenin kullandığı tüm okuma isteklerini, gövde örneklerini ve doğrulama durumunu listeler.
- [Kapsam haritası](KAPSAM.md) şirket ve fon ekranlarını, finansal tabloları, hak kullanımlarını ve KAP’ın abonelikli veri servisini açıklar.
- [Pilot ve doğrulamalar](PILOT.md) örnek girdileri, tarayıcı sonuçlarını, HTTP kontrollerini ve `api-anything` şirket arama tarifini içerir.

## Notlar:

- Site Next.js ile yapılmış. API yolları istemci paketindeki bir sabit tablosunda toplanıyor.
- Sayfa kaynağında kullanıcı verisi toplayan `market-data-tracker.js` adlı bir izleme betiği yükleniyor. API istekleri bu betiğe ihtiyaç duymaz.
