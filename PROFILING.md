# Performans ölçümleri ve öğrenilenler

Kural: **önce algoritma ve veri yerleşimi, sonra derleyici ayarları.** Derleyici ayarları birkaç yüzde kazandırır; yanlış bir şema veya gereksiz bir denetim on kat kaybettirir. Ölçüm yöntemi kardeş proje [tefas-cli](https://github.com/develooper1994/tefas-cli)’deki profiling çalışmasından alındı (`docs/operations/profiling.md`): ısınma turu, tekrarlı ölçüm, hata ayıklama bilgili ayrı bir derleme profili, örnekleyici profiler.

## Ölçüm düzeni

- Girdi: 2026 yılı 3. dönem pazar arşivi (`kap_statements_2026_3.zip`, 24,5 MB, 665 finansal tablo).
- Çıktı: 665 tablo, 438.045 satır, 1.758.265 hücre.
- Komut: `kapetl --db t.sqlite --quiet statements --archive kap_statements_2026_3.zip` (boş veritabanı, ağ yok).
- En az üç tur; ilk tur ısınmadır. Windows’ta antivirüs ve OneDrive senkronu süreyi oynatır (aynı makinede 7–18 sn arası görüldü); karşılaştırmalar aynı oturumda ve aynı diskte yapılır.

## Sonuçlar

| Sürüm | Süre | Veritabanı |
| --- | --- | --- |
| Python (standart kütüphane, geniş `statement_values`) | 141 sn | 508 MB |
| Rust, normalize şema, FK denetimleri açık | 62 sn (bellekte) | — |
| Rust, normalize şema, FK yok, açık silme | 4,6 sn (bellekte) | — |
| Rust, son hali (diskte, ayrıştırma ve yazma örtüşüyor) | ~7–11 sn | 135 MB |
| Rust, Aralık 2026 yazıcı iyileştirmeleri (aşağıda) | base’e göre −%45 | aynı |

Python ile Rust’ın ürettiği satırlar birebir karşılaştırıldı; görünüm (`statement_values`) üzerinden de aynı sonuç alındı.

## Ne işe yaradı

1. **Şemayı normalize etmek.** Eski tabloda her hücre satırı, satırın etiketini, dipnotunu, sütun başlığını ve tablo türünü tekrar taşıyordu. Satırlar (`statement_lines`), sütun başlıkları (`statement_columns`) ve hücreler (`statement_cells`) ayrıldı. Sütun başlıkları rol bazında tekrarlanıyor (19.352 benzersiz `(statement_id, role, column_key)`), bu yüzden anahtar `role`’ü de içeriyor. Hücre ve sütun tabloları `WITHOUT ROWID`: birincil anahtar zaten verinin kendisi. Sonuç: dosya 508 MB’den 135 MB’ye indi, yazılan bayt sayısı düştü.
2. **Yabancı anahtar denetimlerini kaldırmak.** Normalize şema ilk denemede yavaştı (62 sn). Profil, zamanın SQLite’ın her satırda yaptığı FK aramalarında geçtiğini gösterdi. Bu üç tablodan FK tanımları çıkarıldı; bütünlüğü `delete_statement` sağlıyor (bir tablo yeniden yüklenirken önce hücreleri, satırları, sütunları açıkça siliyor). 13 kat hızlanma.
3. **Ayrıştırma ile yazmayı örtüştürmek.** Arşivdeki dosyalar rayon ile paralel ayrıştırılıyor (96’lık parçalar), sonuçlar `sync_channel(1)` üzerinden tek yazıcıya akıyor. SQLite tek yazıcıyla en hızlı; CPU çekirdekleri ayrıştırmayla meşgulken yazıcı hiç beklemiyor. Kanalın kapasitesi 1: bellek, bir parçadan fazla birikmiyor.
4. **Hazırlanmış ifadeler ve tek işlem.** Her tablo tek işlemde; `prepare_cached` ile ifadeler yeniden derlenmiyor.

## Yazıcı iyileştirmeleri (Aralık 2026)

Ölçüm Linux’ta (4 çekirdek), sentetik bir arşivle yapıldı: depodaki iki örnek tablonun (`asels`, `ulufa`) 665 kopyası, 22 MB, 322.979 satır, 1.837.182 hücre. İkililer aynı oturumda sırayla, birbirinin arasına karışarak (her turda her ikili bir kez) en az beş kez çalıştırıldı; medyan verildi. samply profili yazıcı iş parçacığının darboğaz olduğunu gösterdi (yazıcı ~5.600 örnek, her ayrıştırıcı ~1.300).

| Adım | Medyan | Neden |
| --- | --- | --- |
| `dev` (başlangıç) | 6,0–6,2 sn | — |
| Parça başına tek savepoint (`Store::store_statements`) | 4,2 sn | Tablo başına savepoint bir işlemin içinde açılınca SQLite dokunduğu her sayfayı alt günlüğe (`subjournalPageIfRequired`, `memjrnlWrite`) kopyalıyordu: yazıcı zamanının ~%18’i. Artık her 96’lık parça en dıştaki tek savepoint; parça yarıda hata verirse yalnızca o parça geri alınır. |
| Ayrıştırılmış parçayı başka iş parçacığında bırakmak, `FxHashSet` | ~3,9 sn | Yüz binlerce hücrenin belleğini geri vermek yazıcının ~%7’siydi; SipHash ~%3. |
| WAL denetim noktasını yükleme sonuna ertelemek | ~3,86 sn | Otomatik denetim noktası her 1000 sayfada aynı sayfaları veritabanına yeniden kopyalıyordu (~%6). |
| mimalloc (yalnızca `kapetl` ikilisi) | ~%6 daha hızlı | Ayırıcı yükü hem yazıcıda hem ayrıştırıcılarda. |
| Etiket dizinini büyük yüklemede sona bırakmak (`Store::bulk_load`) | 3,45 sn | Etiketler rastgele sırada gelir; dizine her satırda rastgele bir B-ağacı eklemesi yerine sonda tek seferlik sıralı kurulum. |

Toplam: 6,2 sn → 3,45 sn (yaklaşık −%45). Üretilen veritabanının içeriği (`statements`, `statement_values`, `statement_columns`) başlangıç ikilisininkiyle bayt bayt aynı; `integrity_check` temiz.

**Etiket dizini kuralı.** Aşağıdaki “Ne işe yaramadı” listesindeki eski denemenin tersine bu kez kazandırdı: o deneme tablo başına savepoint’lerin sayfa kopyaladığı dönemdeydi. `bulk_load`, dizini yalnızca gelen tablo sayısı veritabanındakine eşit ya da fazlaysa kaldırır (ilk yükleme, boş bir veritabanına arşiv); küçük bir arşiv büyük bir veritabanına eklenirken dizin yerinde kalır, çünkü yeniden kurmak eklemelerden pahalıya gelir. Dizin hata durumunda da yeniden kurulur; süreç ortada ölürse `Store::open` şemayı `IF NOT EXISTS` ile her açılışta yeniden uyguladığı için dizin bir sonraki açılışta geri gelir. Yükleme sürerken aynı veritabanını okuyan bir `serve` etiket aramalarında dizinsiz çalışır (yavaş ama doğru). Sentetik arşivde yalnızca 752 farklı etiket olduğu için ayrıca 438.000 satır ve ~40.000 farklı etiketle saf SQLite benzetimi yapıldı: dizinli ekleme 2,35 sn, sonradan kurma 1,26 sn. Gerçek pazar arşiviyle (Windows dahil) yeniden ölçmek iyi olur.

**Denenip bırakılanlar (bu tur).**

- **Parça boyunu 96’dan 256’ya çıkarmak.** Daha az commit ama ayrıştırma ile yazma daha az örtüşüyor: 3,72 → 4,00 sn. 96 kaldı.
- **zlib-rs.** `zip`’in `deflate` özelliği zaten `flate2/zlib-rs` kullanıyor; açma profilde görünmüyor bile.
- **mimalloc’u Python eklentisine de koymak.** Yapılmadı: tekerlek matrisi (musllinux dahil) C derlemesi ister, kazanç küçük; ikili yeterli.

**Kalan zaman.** Yazıcının ~%83’ü `sqlite3_step` içinde: `statement_lines_statement` ve hücre birincil anahtarına eklemeler (sıralı, ucuz), sayfa önbelleği, commit sırasında WAL `pwrite`. Rust tarafında `bind_text` kopyaları ~%5. Bundan sonrası şema değişikliği (ör. hücrelerde `column_key` metni yerine sütun numarası) ister; bu bir şema sürümü ve göç adımı demek, ayrı bir iş.

## Ne işe yaramadı

- **Toplu yükleme sırasında etiket dizinini kaldırıp sonra kurmak (ilk deneme).** Kazanılan süre dizinin yeniden kurulmasına (~7 sn) gitti. Geri alındı. Aralık 2026’da koşullar değişince koşullu olarak geri geldi (yukarıda).
- **SQLite önbelleğini 512 MB’ye çıkarmak.** Daha yavaş oldu (sayfa yönetimi maliyeti). Varsayılana yakın değer korundu.
- **Ayrı bir `bulk_statements` yolu.** Normal yolla aynı hıza ulaşınca kaldırıldı; iki yol bakım yükü demekti.

## Derleme profilleri

```toml
[profile.release]      # dağıtılan ikili
lto = "thin"
codegen-units = 1
strip = "symbols"

[profile.profiling]    # cargo build --profile profiling
inherits = "release"
debug = true
strip = "none"
```

`panic = "abort"` kullanılmıyor: `kapetl-documents` bozuk PDF’lerde üçüncü taraf ayrıştırıcının paniğini `catch_unwind` ile yakalayıp dosyayı işaretliyor.

## Profil almak

```console
cd rust
cargo build --profile profiling -p kapetl
samply record target/profiling/kapetl --db t.sqlite --quiet statements --archive kap_statements_2026_3.zip
```

Linux’ta `perf record -g` ve `cargo flamegraph --profile profiling` de aynı ikiliyle çalışır.

## Sıradaki adaylar

[IDEAS.md](IDEAS.md) içindeki “Performans” bölümünde: PGO (xtask ile), criterion ile mikro ölçümler, XLS ayrıştırıcısında ayırmaların azaltılması, ekler için mmap. Yazıcı artık büyük ölçüde SQLite’ın kendi işinde; bir sonraki büyük adım hücre tablosunu küçültecek bir şema değişikliği olur.
