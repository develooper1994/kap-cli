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

Python ile Rust’ın ürettiği satırlar birebir karşılaştırıldı; görünüm (`statement_values`) üzerinden de aynı sonuç alındı.

## Ne işe yaradı

1. **Şemayı normalize etmek.** Eski tabloda her hücre satırı, satırın etiketini, dipnotunu, sütun başlığını ve tablo türünü tekrar taşıyordu. Satırlar (`statement_lines`), sütun başlıkları (`statement_columns`) ve hücreler (`statement_cells`) ayrıldı. Sütun başlıkları rol bazında tekrarlanıyor (19.352 benzersiz `(statement_id, role, column_key)`), bu yüzden anahtar `role`’ü de içeriyor. Hücre ve sütun tabloları `WITHOUT ROWID`: birincil anahtar zaten verinin kendisi. Sonuç: dosya 508 MB’den 135 MB’ye indi, yazılan bayt sayısı düştü.
2. **Yabancı anahtar denetimlerini kaldırmak.** Normalize şema ilk denemede yavaştı (62 sn). Profil, zamanın SQLite’ın her satırda yaptığı FK aramalarında geçtiğini gösterdi. Bu üç tablodan FK tanımları çıkarıldı; bütünlüğü `delete_statement` sağlıyor (bir tablo yeniden yüklenirken önce hücreleri, satırları, sütunları açıkça siliyor). 13 kat hızlanma.
3. **Ayrıştırma ile yazmayı örtüştürmek.** Arşivdeki dosyalar rayon ile paralel ayrıştırılıyor (96’lık parçalar), sonuçlar `sync_channel(1)` üzerinden tek yazıcıya akıyor. SQLite tek yazıcıyla en hızlı; CPU çekirdekleri ayrıştırmayla meşgulken yazıcı hiç beklemiyor. Kanalın kapasitesi 1: bellek, bir parçadan fazla birikmiyor.
4. **Hazırlanmış ifadeler ve tek işlem.** Her tablo tek işlemde; `prepare_cached` ile ifadeler yeniden derlenmiyor.

## Ne işe yaramadı

- **Toplu yükleme sırasında etiket dizinini kaldırıp sonra kurmak.** Kazanılan süre dizinin yeniden kurulmasına (~7 sn) gitti. Geri alındı.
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

[IDEAS.md](IDEAS.md) içindeki “Performans” bölümünde: PGO (xtask ile), criterion ile mikro ölçümler, XLS ayrıştırıcısında ayırmaların azaltılması, ekler için mmap.
