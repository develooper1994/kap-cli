# 1.0 yol haritası

1.0, “bundan sonra komut satırını, veritabanını ve Python API’sini haber vermeden kırmayacağım” sözüdür (README, “Kararlılık”). Bu yüzden 1.0’dan önceki işin çoğu yeni özellik değil, dondurulacak arayüzleri gözden geçirmek ve kullanıma açmaktır. Kırıcı değişikliklerin yeri 0.x sürümleridir; 1.0’dan sonra her biri 2.0 demektir.

Her aşamanın bir giriş koşulu, yapılacak işleri ve ölçülebilir bir çıkış koşulu var. Sorumlu: **S** siz (hesap, ayar, karar), **C** Claude/geliştirici (kod, PR).

## Aşama 0 — v0.2.0: ilk yayın

Amaç: paketin gerçek kullanıcıya ulaşması. Kod hazır; eksik olan hesap ayarları.

| İş | Sorumlu |
| --- | --- |
| PyPI’de `kapetl` adını almak; bu depo ve `release.yml` için güvenilir yayıncı tanımı; depoda `pypi` ortamı, `PUBLISH_PYPI=true` | S |
| crates.io’da `kapetl`, `kapetl-*` adlarının boş olduğunu doğrulamak; `crates-io` ortamında `CARGO_REGISTRY_TOKEN`, `PUBLISH_CRATES=true` | S |
| `git tag -a v0.2.0 -m v0.2.0 origin/main && git push origin v0.2.0` | S |
| `site-watch` iş akışını Actions’tan bir kez elle çalıştırmak | S |
| Üç işletim sisteminde kurulum denemesi: `pip install kapetl`, `cargo install kapetl`, sürüm sayfasından ikili; README kurulum tablosunu güncellemek | C |

**Çıkış:** GitHub sürümü, PyPI ve crates.io’da 0.2.0 var; üç kurulum yolu temiz bir makinede `kapetl --version` ve `kapetl find aselsan` (hazır veritabanıyla) çalıştırıyor.

## Aşama 1 — v0.3.0: arayüz gözden geçirmesi (son kırıcı değişiklikler)

Amaç: dondurmadan önce, sonradan değiştirmesi pahalı olan her şeye bir kez bakmak. Bu aşamadaki değişiklikler kırıcı olabilir; hepsi CHANGELOG’da “Değişti” altında yazılır.

**Kapsamı netleştirilecekler** (karar: S, öneri aşağıda):

1. **`serve` JSON API’si** (`/company`, `/financials`, `/news`, … ve yanıt alanları). Öneri: kararlılık kapsamına alınsın; MCP sunucusu ve TUI aynı okuma katmanını kullanacak.
2. **Okuma komutlarının JSON çıktısı** (`company`, `financials`, `news`, `calendar`, `find`, `search`, `status`, `sources` için `--format json|jsonl|csv` alan adları). Öneri: kapsamda; Python `Database` metotları aynı yapıları döndürüyor. Tablo görünümü kapsam dışı kalır.
3. **Ortam değişkeni `KAPETL_DB` ve varsayılan veritabanı yolu.** Öneri: kapsamda.
4. **`raw` sütunları** (KAP’ın ham JSON’u). Öneri: sütun var olmaya devam eder, içeriği KAP’a bağlıdır (README’de yazıyor).

**Gözden geçirilecekler** (C, bulguları PR olarak):

- Komut satırı tutarlılığı: `status` ve `schema` komutlarında `--format` yok; `company` ve `sql` varsayılan olarak JSON, diğerleri tablo veriyor; `--period` değerleri (`yıllık`, `tümü`, dönem numaraları) belgelenmiş bir liste olmalı; `items --template` büyük harf (`GENERAL`) istiyor, diğer seçenekler küçük harf. Gerekirse eski biçim takma ad olarak kalır.
- Çıkış kodları: `check --bundle` yeni API yolu bulduğunda 0 dönüyor; 2 dönmeli mi? (Öneri: evet, `site-watch` zaten yeni yolları sorun sayıyor.)
- Şema: sütun adlarının tutarlılığı (`stock_code` / `code`, tarih sütunlarının biçimi ve saat dilimi), eksik indeksler, görünümlerin (`v_*`) adları. Değişen her tablo `SCHEMA_VERSION` artışı ve bir geçiş adımı gerektirir.
- Python API: hata türleri (`KapError`, `BlockedError`) yeterli mi; uzun çağrılarda GIL bırakma (kırıcı değil, ama dondurmadan önce imzaları etkileyebilir); `_kapetl.pyi` belgelendirmesi.
- JSON çıktıları ve `serve` yanıtları için de CLI/şema/Python’daki gibi anlık görüntü testleri (kapsama alınanlar için).
- Kullanımdan kaldırma kuralı: 1.0 sonrasında bir seçenek ya da sütun önce bir MINOR sürümde “kullanımdan kalkacak” uyarısıyla işaretlenir, en erken bir sonraki MAJOR’da kaldırılır. README’ye yazılır.

**Gözden geçirme bulguları** (Aralık 2026):

| Bulgu | Sonuç |
| --- | --- |
| `items --template` yalnızca büyük harf | Düzeltildi: harf büyüklüğü önemsiz, eski yazım geçerli. |
| `--period` değerleri belgesiz | Düzeltildi: yardım metni ve README kabul edilen yazımları listeliyor. |
| `check --bundle` yeni yolda 0 | Düzeltildi: 2 dönüyor. |
| `status`, `schema` için `--format` yok | Olduğu gibi kalıyor: `status` iç içe bir JSON nesnesi, `schema` SQL metni; tabloya dökülecek satırları yok. |
| `company` ve `sql` varsayılanı JSON | Olduğu gibi kalıyor: `company` tek bir iç içe kayıt, `sql` çoğunlukla betiklerden çağrılıyor; `--format table` ikisinde de var. |
| Kullanımdan kaldırma kuralı | README’ye yazıldı (“Kararlılık”). |
| Python’da uzun çağrılar GIL’i tutuyor | Düzeltildi: ağ işleri ve `load_archive` GIL’i bırakıyor; imzalar değişmedi. |
| Hata türleri (`KapError`, `BlockedError`) | Olduğu gibi kalıyor; mesajlar artık çözüm önerisi içeriyor. |
| Şema adları, indeksler, `v_*` görünümleri | Olduğu gibi kalıyor: `stock_code` şirket tablolarında, `code` hem şirket hem fon kodu taşıyan tablolarda (`funds`, `expected_filings`); `expected_filings.year` metin, çünkü fon kurallarında yıl yok; sorgulanan her sütunun indeksi var. Saat biçimi README’ye yazıldı. |
| Dört kapsam kararı | Önerildiği gibi kabul edildi: `serve` API’si, okuma komutlarının JSON çıktısı ve `KAPETL_DB` kapsamda; `raw` sütunları var olmaya devam eder, içerikleri KAP’a bağlıdır (README, “Kararlılık”). |
| JSON çıktıları ve `serve` için anlık görüntü testleri | Eklendi: [output_surface.rs](rust/crates/cli/tests/output_surface.rs). |
| 0.2 veritabanının taşınması | Test eklendi (numarasız, tam şemalı, verili veritabanı açılıp numaralanıyor, veri korunuyor); 0.1 düzeni için eski test duruyor. |

**Çıkış:** dört kapsam kararı README’de; gözden geçirme bulgularının hepsi ya düzeltilmiş ya da “olduğu gibi kalıyor” diye kayda geçmiş; kapsamdaki her arayüzün anlık görüntü testi var; v0.3.0 yayımlandı.

## Aşama 2 — sağlamlık ve belgeler (v0.4.0 yerine 1.0.0-rc.1 ile çıktı)

Amaç: 1.0 kullanıcısının beklediği işletim güvenini sağlamak. Bu aşamada kırıcı değişiklik yapılmaz; yapılması gerekirse Aşama 1’e dönülür.

- `site-watch` en az dört hafta çalışmış, açtığı her issue kapanmış (site değişikliği bir yama sürümüyle karşılanmış) olmalı. (S izler, C düzeltir.) — 7 Aralık 2026’dan beri günlük çalışıyor; en erken 4 Ocak 2027’de tamamlanır.
- Sıfırdan kurulum testi: boş veritabanına `kapetl build` (varsayılan aralık) bir kez baştan sona; süre, istek sayısı ve veritabanı boyutu PROFILING.md’ye. KAP’a yük bindirmemek için tek seferlik ve `--interval 1` ile. (C, sizin onayınızla.)
- 0.1 Python sürümüyle ve 0.2 ile oluşturulmuş gerçek bir veritabanının açılıp taşındığının denenmesi. (C) — Testlerle tamam (`migrates_old_database`, `database_from_0_2_keeps_its_data`); kullanıcının elindeki gerçek bir veritabanıyla bir kez denenmesi önerilir.
- İngilizce kısa README (PyPI ve crates.io sayfaları için): ne yapar, kurulum, üç örnek, Türkçe README’ye bağlantı. (C)
- Hata mesajları: en sık beş hata (WAF/429, ağ yok, veritabanı kilitli, bilinmeyen şirket adı, daha yeni şema) için anlaşılır mesaj ve çözüm önerisi; testlerle. (C) — Tamam: beşinin de mesajı çözüm söylüyor (ilk üçü için ortak `pipeline::hint`, testli).
- İngilizce README — Tamam: [rust/crates/py/README.md](rust/crates/py/README.md), PyPI ve crates.io sayfası.
- Fuzzing ve Miri CI’da yeşil; açık güvenlik bildirimi yok (`cargo-deny`). (C)

**Çıkış:** yukarıdakilerin hepsi tamam ve kapsamdaki arayüzlerde 0.3.0’dan beri kırıcı değişiklik yok. Ayrı bir v0.4.0 yayımlanmadı (kullanıcı kararı, 11 Aralık 2026): bu aşamanın işleri `1.0.0-rc.1` ile çıktı; açık kalan `site-watch` süresi ve sıfırdan kurulum ölçümü 1.0.0’dan önce tamamlanır.

## Aşama 3 — v1.0.0-rc.1 → v1.0.0

- `scripts/version.sh bump 1.0.0-rc.1`, sürüm. — 11 Aralık 2026’da hazırlandı. PyPI’de `1.0.0rc1` ön sürüm olarak görünür, `pip install kapetl` onu seçmez; denemek isteyen `pip install --pre kapetl` kullanır.
- En az iki hafta: yeni kırıcı bulgu çıkmazsa `scripts/version.sh bump 1.0.0`. Kırıcı bir bulgu çıkarsa düzeltilir, `rc.2` ile süre baştan başlar.
- 1.0 sonrası: yeni özellikler (IDEAS.md: MCP, TUI, `--as-of`, varlık röntgeni …) MINOR sürümlerle gelir.

## Takip

Her aşama için GitHub’da bir milestone ve iş başına bir issue açılabilir; bu dosya özet olarak kalır ve aşama bittikçe güncellenir.
