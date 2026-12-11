# Değişiklik günlüğü

Bu dosya [Keep a Changelog](https://keepachangelog.com/tr-TR/1.1.0/) biçimini, sürüm numaraları [Anlamsal Sürümleme](https://semver.org/lang/tr/) kurallarını izler. Sürüm yayımlama adımları README’nin “Sürümleme” bölümündedir.

## [Unreleased]

### Değişti

- Sürümler otomatik: sürüm numarası etiketsiz bir commit `main`’e gelince `release.yml` derler, etiketi ve GitHub sürümünü oluşturur, ayarlıysa PyPI ve crates.io’ya yayımlar. Elle etiket göndermek de çalışmaya devam eder.
- README’de OpenSSF Scorecard ve ön sürümleri de gösteren sürüm rozetleri; haftalık Scorecard taraması (`scorecard.yml`).

## [1.0.0-rc.1] - 2026-12-11

1.0 için ilk ön sürüm. README’nin “Kararlılık” bölümündeki söz 1.0.0 ile başlar; bu ön sürümde bulunan kırıcı bir sorun düzeltilip `rc.2` çıkarılır. Plandaki ayrı bir v0.4.0 yayımlanmadı; Aşama 2’nin işleri bu sürümde.

### Eklendi

- `--refresh`: `find`, `company`, `financials`, `news`, `search` ve `calendar` önce okudukları verinin `update`’teki karşılığını KAP’tan artımlı olarak çeker, sonra yerel veritabanından okur. Python’da aynı metotlara `refresh=False` parametresi. Varsayılan davranış (yalnızca yerel okuma) değişmedi.
- `kapetl query disclosures` ile simge ve tarih aralığına göre salt okunur yerel bildirim sorgusu ve `serve --local` kipinde buna karşılık gelen `GET /v1/datasets/disclosures` uç noktası.
- `status --local` ve `GET /v1/status`: arşivi oluşturmadan veya değiştirmeden sürümlü bildirim arşivi durumu.
- `update disclosures` ve `backfill disclosures`: yalnızca şirket bildirim başlıklarını yükler ve JSON sonuç makbuzu üretir.
- Sürümlü yerel durum, başarıyla tamamlanan son kapsamlı bildirim yükleme girişiminin sonucunu ve UTC zamanını gösterir.

### Değişti

- Finansal tablo arşivi yüklemesi (`statements --archive`, Python’da `load_archive`) yaklaşık %45 daha hızlı: tablo başına savepoint yerine parça başına tek savepoint, WAL denetim noktası yükleme sonunda, boş ya da küçük bir veritabanına büyük yüklemede `statement_lines_label` dizini sonda tek seferde kurulur, `kapetl` ikilisi mimalloc ayırıcısını kullanır. Ölçümler PROFILING.md’de. Bir parçada hata olursa artık tek tablo değil o parçanın tamamı geri alınır; önceki parçalar kayıtlı kalır.

### Düzeltildi

- `--year` artık 1–9999 dışındaki yılları ve `son 0` gibi boş aralıkları reddeder; önceden çok büyük bir yıl 32 bite sığdırılırken bozuluyor, `1-99999999999` gibi bir aralık milyarlarca elemanlı liste kurmaya çalışıyordu.
- `ca --month` 1–12 dışındaki ayları reddeder (önceden KAP’a 13. ay istenebiliyordu).
- XLSX’te ve ham değerlerde Python `int(float(x))` karşılığı `NaN`, sonsuz ve `i64` dışı değerlerde 0 ya da sınır değeri yerine hata/boş verir.
- `serve`: negatif `limit` varsayılan değere düşer.

### Güvenlik

- `serde_json` 1.0.157’ye yükseltildi (RUSTSEC-2026-0649, -0650, -0659); `serde` 1.0.229’un geri çekilen sürümü 1.0.230 ile değiştirildi.

## [0.3.0] - 2026-12-06

### Değişti

- `check --bundle`, sitenin betiklerinde bilinmeyen bir API yolu bulduğunda da 2 ile çıkar (`site-watch` bunu zaten sorun sayıyordu).
- `items --template` büyük/küçük harf ayırmaz (`finance` = `FINANCE`).
- Python: uzun ağ işleri (`build`, `update`, `reference`, `details`, `latest`) ve `load_archive` GIL’i bırakır.
- PyPI ve crates.io sayfaları kısa bir İngilizce README gösterir; Python kullanımı Türkçe README’ye taşındı.

### Eklendi

- Yerel, makine okunur özellik keşfi: `kapetl capabilities --format json` ve `GET /v1/capabilities`; İngilizce çevrimdışı CodeAct örneği.
- Sık hatalar için çözüm önerisi (komut satırında ve Python hata mesajlarında): ağ yok, veritabanı başka bir program tarafından kilitli, KAP istekleri sınırlıyor.
- `--period`/`--periods` yardım metinleri kabul edilen yazımları listeler; README’de dönem yazımları ve kullanımdan kaldırma kuralı.
- Kararlılık kapsamı kesinleşti: okuma komutlarının JSON çıktısı, yerel HTTP API (`serve`) ve `KAPETL_DB` de sözün içinde; saat biçimi belgelendi. JSON çıktısı ve `serve` uç noktaları için anlık görüntü testi.
- 0.2 ile oluşturulmuş (numarasız) bir veritabanının verisiyle birlikte taşındığını gösteren test.

## [0.2.0] - 2026-12-06

İlk etiketli sürüm. 0.1, etiketlenmemiş Python uygulamasıydı.

### Eklendi

- Rust çalışma alanı: `kapetl-types`, `kapetl-parse`, `kapetl-net`, `kapetl-store`, `kapetl-documents` kütüphaneleri ve `kapetl` komut satırı aracı.
- `kapetl` Python paketi (PyO3/maturin, abi3, Python 3.9+): `kapetl` modülü ve komutu.
- Bildirim ekleri için belge katmanı (PDF, Office, HTML metin çıkarma).
- CI: biçim, clippy, rustdoc, üç işletim sisteminde testler, MSRV 1.89, Python testleri, `cargo-deny`, AddressSanitizer, Miri, altı hedefli fuzzing ve kapsam ölçümü.
- Sürüm iş akışı: beş hedef için ikili, Python wheel’leri, sdist ve GitHub sürümü; isteğe bağlı PyPI ve crates.io yayını.
- `scripts/version.sh`: sürüm tutarlılığı denetimi ve sürüm yükseltme.
- Veritabanı şema sürümü (`PRAGMA user_version`, şu an 1). Numarasız (0.1/0.2) veritabanları açılışta taşınıp numaralanır; daha yeni bir sürümün veritabanı reddedilir. `Store::schema_version`.
- Kararlılık sözü (README, “Kararlılık”) ve onu koruyan anlık görüntü testleri: komut satırı, veritabanı şeması, Python API; Python tip saplamasının (`_kapetl.pyi`) modülle uyumu da denetlenir.
- `site-watch` iş akışı: her gün `kapetl check --bundle`; site değişikliğinde tek bir issue açar, düzelince kapatır.
- README’de kullanım koşulları bölümü; 1.0 yol haritası (`ROADMAP.md`).

### Değişti

- 0.1 sürümünün geniş `statement_values` tablosuyla oluşturulmuş veritabanları ilk açılışta yeni biçime taşınır.
- `chrono` yerine `jiff`; `ureq` 3 (rustls + ring), `zip` 9, `quick-xml` 0.42, `rusqlite` 0.43, `thiserror` 2.

### Düzeltildi

- ZIP üyesi okumaları 256 MiB ile sınırlandı; bozuk başlıklı XLSX/ZIP dosyaları artık bellek tüketmiyor (fuzzing bulgusu).
- RustSec güvenlik bildirimleri (bağımlılık güncellemeleriyle).

[Unreleased]: https://github.com/develooper1994/kap-cli/compare/v1.0.0-rc.1...HEAD
[1.0.0-rc.1]: https://github.com/develooper1994/kap-cli/compare/v0.3.0...v1.0.0-rc.1
[0.3.0]: https://github.com/develooper1994/kap-cli/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/develooper1994/kap-cli/releases/tag/v0.2.0
