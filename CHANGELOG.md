# Değişiklik günlüğü

Bu dosya [Keep a Changelog](https://keepachangelog.com/tr-TR/1.1.0/) biçimini, sürüm numaraları [Anlamsal Sürümleme](https://semver.org/lang/tr/) kurallarını izler. Sürüm yayımlama adımları README’nin “Sürümleme” bölümündedir.

## [Unreleased]

### Eklendi

- Veritabanı şema sürümü (`PRAGMA user_version`, şu an 1). Numarasız (0.1/0.2) veritabanları açılışta taşınıp numaralanır; daha yeni bir sürümün veritabanı reddedilir. `Store::schema_version`.
- Kararlılık sözü (README, “Kararlılık”) ve onu koruyan anlık görüntü testleri: komut satırı, veritabanı şeması, Python API; Python tip saplamasının (`_kapetl.pyi`) modülle uyumu da denetlenir.
- `site-watch` iş akışı: her gün `kapetl check --bundle`; site değişikliğinde tek bir issue açar, düzelince kapatır.
- README’de kullanım koşulları bölümü; 1.0 yol haritası (`ROADMAP.md`).

### Düzeltildi

- crates.io’nun zorunlu tuttuğu `description` alanı `kapetl-types`, `-parse`, `-net` ve `-store` crate’lerine eklendi; `scripts/version.sh check` artık eksik açıklamayı yakalar.

## [0.2.0] - 2026-12-06

İlk etiketli sürüm. 0.1, etiketlenmemiş Python uygulamasıydı.

### Eklendi

- Rust çalışma alanı: `kapetl-types`, `kapetl-parse`, `kapetl-net`, `kapetl-store`, `kapetl-documents` kütüphaneleri ve `kapetl` komut satırı aracı.
- `kapetl` Python paketi (PyO3/maturin, abi3, Python 3.9+): `kapetl` modülü ve komutu.
- Bildirim ekleri için belge katmanı (PDF, Office, HTML metin çıkarma).
- CI: biçim, clippy, rustdoc, üç işletim sisteminde testler, MSRV 1.89, Python testleri, `cargo-deny`, AddressSanitizer, Miri, altı hedefli fuzzing ve kapsam ölçümü.
- Sürüm iş akışı: beş hedef için ikili, Python wheel’leri, sdist ve GitHub sürümü; isteğe bağlı PyPI ve crates.io yayını.
- `scripts/version.sh`: sürüm tutarlılığı denetimi ve sürüm yükseltme.

### Değişti

- 0.1 sürümünün geniş `statement_values` tablosuyla oluşturulmuş veritabanları ilk açılışta yeni biçime taşınır.
- `chrono` yerine `jiff`; `ureq` 3 (rustls + ring), `zip` 9, `quick-xml` 0.42, `rusqlite` 0.43, `thiserror` 2.

### Düzeltildi

- ZIP üyesi okumaları 256 MiB ile sınırlandı; bozuk başlıklı XLSX/ZIP dosyaları artık bellek tüketmiyor (fuzzing bulgusu).
- RustSec güvenlik bildirimleri (bağımlılık güncellemeleriyle).

[Unreleased]: https://github.com/develooper1994/kap-cli/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/develooper1994/kap-cli/releases/tag/v0.2.0
