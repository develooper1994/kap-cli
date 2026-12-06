# Fikirler ve yol haritası

Yapılması düşünülen işler. Öncelik sırası yaklaşık; her biri ayrı bir değişiklik olarak ele alınabilir.

## Yapay zekâ ve kod ile kullanım

- **MCP sunucusu.** `kapetl mcp` alt komutu: `find`, `company`, `financials`, `news`, `search`, `sql` araçlarını Model Context Protocol üzerinden sunsun. `serve` ile aynı salt okunur okuma katmanını kullanır; ajanlar kurulum yapmadan sorgular.
- **Hazır oranlar görünümü.** `v_ratios`: cari oran, net kâr marjı, özkaynak oranı, borç/özkaynak gibi oranlar, kümülatif dönemlerden çeyreklik ve son 12 ay değerleri. Şablon farkları (banka, sigorta) ayrı görünümlerde.
- **XBRL kalem eşlemesi.** `statement_lines.label` ile `statement_items` arasında kalıcı bir eşleme tablosu; etiket değişse de aynı kalem aynı kimlikle sorgulanır.
- **Python’da GIL bırakma.** Uzun ağ ve ayrıştırma çağrılarında `py.allow_threads`; defterde arka planda güncelleme yapılabilsin.
- **Arrow / Polars çıktısı.** `Database.query_arrow()` ve `--format parquet`; büyük sorgular sıfır kopyayla pandas/polars’a geçsin.
- **Doğal dilden SQL için şema özeti.** `kapetl schema --for-llm`: tablo açıklamaları, örnek satırlar ve tuzaklar (ölçek, kümülatif dönem) tek metinde.

## Veri

- **Fiyat ve fon hatları.** Fonlar için [tefas-cli](https://github.com/develooper1994/tefas-cli), diğer varlıklar için [NOTES-PRICES.md](NOTES-PRICES.md). Ortak anahtarlarla (`stock_code`, fon kodu, tarih) aynı veritabanına bağlanacak.
- **Hak kullanımlarından fiyat düzeltme katsayıları.** Bedelli/bedelsiz sermaye artırımı ve temettü bildirimlerinden düzeltme tablosu.
- **Bildirim farkları.** Düzeltilmiş finansal tabloların önceki sürümle satır satır farkı (`v_statement_revisions`).
- **İngilizce bildirimler.** `--lang en` ile çekilen metinlerin Türkçeleriyle eşlenmesi.
- **Genel kurul ve temettü takvimi.** `documents.fields` içinden çıkarılan tarihlerin takvim görünümüne eklenmesi.

## İşletim

- **Zamanlanmış güncelleme.** `kapetl daemon --at 19:15`: işlem günlerinde `update` ve `check`, hata olursa çıkış kodu ve isteğe bağlı bildirim (webhook). Windows Görev Zamanlayıcı ve systemd timer örnekleri.
- **Anlık görüntü dağıtımı.** Günlük veritabanının sıkıştırılmış kopyası (zstd) ve fark dosyaları; herkes KAP’a yük bindirmeden aynı veriyi indirebilsin.
- **Site değişikliği uyarısı.** `check` sonucu `changed` olduğunda GitHub issue açan zamanlanmış iş akışı.

## Performans

Ölçümler ve öğrenilenler [PROFILING.md](PROFILING.md) dosyasında.

- **PGO.** tefas-cli’deki gibi bir `xtask pgo`: arşiv yüklemesini eğitim girdisi olarak çalıştırıp `cargo pgo` ile yeniden derlesin. Beklenti: ayrıştırmada %5–15.
- **criterion ölçümleri.** XLS ayrıştırıcısı, Java byte[] sarmalayıcısı, Türkçe katlama (`fold`) ve belge çözümlemesi için `benches/`; CI’da gerileme karşılaştırması.
- **Ayrıştırıcıda ayırmaları azaltmak.** Hücre metinleri için `Cow<str>` ve yeniden kullanılan tamponlar; `memchr` ile etiket taraması.
- **Ekler için mmap.** Büyük PDF ve ZIP dosyalarında kopyasız okuma.
- **SQLite ayarları.** `page_size = 8192` ve `WITHOUT ROWID` tablolar için ölçüm; yükleme sırasında `synchronous = OFF`, sonunda `NORMAL`.

## Denetim ve güvenlik

- Fuzz derlemlerini (corpus) depoda saklamak ve OSS-Fuzz başvurusu.
- `cargo-semver-checks` ile kütüphane API kırılmalarının sürüm öncesi yakalanması.
- Sürüm ikilileri için SLSA kaynak kanıtı (`actions/attest-build-provenance`) ve SBOM (`cargo cyclonedx`).
- `cargo-mutants` ile testlerin gerçekten hata yakaladığının ölçülmesi.
