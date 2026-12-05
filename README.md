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

`kapetl` KAP verisini tarayıcı, çerez veya anahtar olmadan çekip tek bir SQLite dosyasına yükler. Python 3.8+ ve standart kütüphane yeterlidir; sunucuda, CI’da veya zamanlanmış görevde çalışır.

```console
python -m kapetl --db kap.sqlite reference              # şirketler, fonlar, konular, kalem listeleri
python -m kapetl --db kap.sqlite disclosures --days 30   # bildirim üst verisi (sonra kaldığı yerden devam eder)
python -m kapetl --db kap.sqlite details --limit 500     # bildirim metinleri ve ek listeleri
python -m kapetl --db kap.sqlite statements --year 2025 --period 1-4   # tüm piyasanın finansal tabloları
python -m kapetl --db kap.sqlite statements --year 2025 --period 4 --stock ASELS
python -m kapetl --db kap.sqlite items --year 2023-2025 --period 4 --item ifrs-full_Assets,ifrs-full_Revenue
python -m kapetl --db kap.sqlite expected                # önümüzdeki 30 günün beklenen bildirimleri
python -m kapetl --db kap.sqlite ca                      # bu ay ve gelecek ayın hak kullanım takvimi
python -m kapetl --db kap.sqlite attachments --ext pdf --dir kap_files
python -m kapetl --db kap.sqlite run                     # günlük artımlı çalışma
python -m kapetl --db kap.sqlite status
```

Yapay zekâ veya başka bir araç veriyi salt okunur SQL ile alır:

```console
python -m kapetl --db kap.sqlite sql "SELECT stock_code, year, period, value FROM v_statement_lines WHERE label = 'TOPLAM VARLIKLAR' AND is_current = 1"
python -m kapetl --db kap.sqlite search "temettü" --format json
python -m kapetl --db kap.sqlite schema
```

| Tablo | İçerik |
| --- | --- |
| `companies`, `funds`, `company_groups`, `subjects`, `statement_items` | Başvuru verisi; `company_groups` endeks, sektör ve pazar üyelikleridir. `raw` sütunu KAP’ın tüm alanlarını JSON olarak saklar. |
| `disclosures` | Bildirim üst verisi, `disclosure_index` anahtarıyla. |
| `disclosure_bodies`, `attachments`, `disclosure_search` | Bildirim metni, ekler ve FTS5 tam metin dizini. |
| `statements`, `statement_values` | Finansal tablonun tüm satırları: tablo türü (`balance_sheet`, `income_statement`, `comprehensive_income`, `cash_flow`, `equity_changes`, `off_balance_sheet`), satır, dipnot, sütun etiketi, `is_current` ve değer. Ölçek `statements.scale` sütunundadır (ör. 1000). |
| `item_values` | `compareItems` ile çekilen XBRL kalemleri (`ifrs-full_Assets` gibi). |
| `expected_filings`, `ca_events` | Beklenen bildirim pencereleri ve hak kullanım takvimi. |
| `etl_state`, `etl_runs` | Artımlı işlerin su seviyeleri ve çalışma günlüğü. |
| `v_statement_lines`, `v_latest_statements` | Tablo satırlarını şirket ve dönemle birleştiren görünümler. |

Tüm işler yeniden çalıştırılabilir (upsert). İstekler arasında varsayılan 0,5 sn beklenir (`--interval`). Geçici hatalar üstel bekleme ile yeniden denenir. Veritabanı yolu `KAPETL_DB` ortam değişkeniyle de verilebilir. Örnek zamanlanmış görev (cron):

```console
15 19 * * 1-5  cd /srv/kap && python -m kapetl --db kap.sqlite --quiet run
```

İlk kurulumda geçmiş veri için `disclosures --since 2020-01-01` ve dönem dönem `statements --year 2020-2025` çalıştırın. Pazar arşivi dönem başına yaklaşık 25 MB ve 3 dakikadır.

Yapay zekâ ajanları için analiz kuralları ve örnek sorgular [.claude/skills/kap-analysis/SKILL.md](.claude/skills/kap-analysis/SKILL.md) dosyasındadır (ölçek, kümülatif dönemler, düzeltmeler, sektör şablonları).

## İnceleme kayıtları

- [API başvurusu](API.md) ve [api-reference.json](api-reference.json) sitenin kullandığı tüm okuma isteklerini, gövde örneklerini ve doğrulama durumunu listeler.
- [Kapsam haritası](KAPSAM.md) şirket ve fon ekranlarını, finansal tabloları, hak kullanımlarını ve KAP’ın abonelikli veri servisini açıklar.
- [Pilot ve doğrulamalar](PILOT.md) örnek girdileri, tarayıcı sonuçlarını, HTTP kontrollerini ve `api-anything` şirket arama tarifini içerir.

## Notlar:

- Site Next.js ile yapılmış. API yolları istemci paketindeki bir sabit tablosunda toplanıyor.
- Sayfa kaynağında kullanıcı verisi toplayan `market-data-tracker.js` adlı bir izleme betiği yükleniyor. API istekleri bu betiğe ihtiyaç duymaz.
