# Değişiklik günlüğü

Bu dosya [Keep a Changelog](https://keepachangelog.com/tr-TR/1.1.0/) biçimini, sürüm numaraları [Anlamsal Sürümleme](https://semver.org/lang/tr/) kurallarını izler. Sürüm yayımlama adımları README’nin “Sürümleme” bölümündedir.

## [Unreleased]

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
