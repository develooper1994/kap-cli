<h1 align="center">
  <img src=".github/readme-cover.webp" alt="KAP CLI" width="1280" height="400">
</h1>

<p align="center"><b>KAP bildirimleri ve finansal veriler, tek bir SQLite dosyasında.</b></p>

<p align="center">
  <a href="https://github.com/develooper1994/kap-cli/actions/workflows/ci.yml"><img alt="CI durumu" src="https://github.com/develooper1994/kap-cli/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/develooper1994/kap-cli/actions/workflows/release.yml"><img alt="Paketleme durumu" src="https://github.com/develooper1994/kap-cli/actions/workflows/release.yml/badge.svg"></a>
  <a href="https://scorecard.dev/viewer/?uri=github.com/develooper1994/kap-cli"><img alt="OpenSSF Scorecard" src="https://api.scorecard.dev/projects/github.com/develooper1994/kap-cli/badge"></a>
</p>

<p align="center">
  <a href="https://github.com/develooper1994/kap-cli/releases/latest"><img alt="Son kararlı sürüm" src="https://img.shields.io/github/v/release/develooper1994/kap-cli?sort=semver&amp;label=s%C3%BCr%C3%BCm"></a>
  <a href="https://github.com/develooper1994/kap-cli/releases"><img alt="Son ön sürüm" src="https://img.shields.io/github/v/release/develooper1994/kap-cli?include_prereleases&amp;sort=semver&amp;label=%C3%B6n%20s%C3%BCr%C3%BCm"></a>
  <a href="LICENSE"><img alt="Lisans: MIT" src="https://img.shields.io/badge/lisans-MIT-blue"></a>
  <a href="#kurulum"><img alt="Paketler: Linux, Windows ve macOS" src="https://img.shields.io/badge/platformlar-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey"></a>
</p>

<p align="center">
  <a href="#kurulum">Kurulum</a> ·
  <a href="#çevrimdışı-veritabanı">Çevrimdışı kullanım</a> ·
  <a href="https://github.com/develooper1994/kap-cli/releases">Sürümler</a>
</p>

KAP’ın ([kap.org.tr](https://www.kap.org.tr)) herkese açık verisini tarayıcı, çerez girişi veya anahtar olmadan çekip tek bir SQLite dosyasına yükleyen ETL: `kapetl`. Çekirdek Rust ile yazılmıştır; tek bir ikili dosyadır, sunucuda, CI’da veya zamanlanmış görevde çalışır. Aynı motor Python paketi olarak da kullanılabilir.

Şirket, fon, endeks, sektör, dönem ve kalem **kod veya adla** verilir; KAP’ın iç numaralarını bilmek gerekmez. Belirsiz bir ad yazılırsa adaylar listelenir.

## Kurulum

| Yol | Komut |
| --- | --- |
| Hazır ikili | [Releases](https://github.com/develooper1994/kap-cli/releases) sayfasından işletim sistemine uygun arşiv (Linux x86_64/aarch64, Windows, macOS) |
| Python | `pip install kapetl` (hem `kapetl` komutu hem `import kapetl`) |
| Kaynaktan | `cargo install --path rust/crates/cli` (Rust 1.89+) |

Python kullanımı aşağıda, “Kod ile kullanım” bölümünde. PyPI ve crates.io sayfaları için kısa İngilizce tanıtım: [rust/crates/py/README.md](rust/crates/py/README.md).

## Çevrimdışı veritabanı

```console
kapetl build --since 2020-01-01            # oluştur: başvuru, bildirimler, 2020'den bugüne tüm finansal tablolar
kapetl build --since 2015-01-01            # daha eski tarihleri ekle (yalnızca eksik aralık indirilir)
kapetl update                              # güncelle: yeni bildirimler, metinler, yeni tablolar, takvimler
kapetl status                              # neler yüklü, su seviyeleri, son çalışmalar
kapetl sources                             # her tablonun verisi KAP'ın hangi çağrısından geliyor
kapetl check                               # KAP çağrıları hâlâ aynı mı (site değişikliği denetimi)
```

`build` kesilip yeniden çalıştırılabilir; biten pazar arşivleri ve kapsanan tarihler atlanır. Okuma komutları (`find`, `company`, `financials`, `news`, `calendar`, `search`, `sql`) ağa çıkmaz.

Veritabanının adı ve yeri sabit değildir: `--db yol.sqlite` veya `KAPETL_DB` ortam değişkeni. İkisi de yoksa kullanıcı veri dizini kullanılır (Windows’ta `%APPDATA%\kapetl\kap.sqlite`, Linux’ta `~/.local/share/kapetl/kap.sqlite`, macOS’ta `~/Library/Application Support/kapetl/kap.sqlite`).

## Okuma

```console
kapetl find "türk hava"                    # şirket, fon, endeks, sektör, kalem ara
kapetl company aselsan                     # özet: endeksler, sektör, pazar, işlem durumu, yüklü dönemler
kapetl financials ASELS --period yıllık --table bilanço,gelir
kapetl news "iş bankası" --days 30 --class "özel durum"
kapetl calendar --days 14                  # beklenen bildirimler ve hak kullanımları
kapetl search "temettü"                    # bildirim metinlerinde ve eklerinde tam metin arama
kapetl latest                              # en yeni bildirimler, canlı (veritabanına da yazılır)
kapetl sql "SELECT stock_code, title, listing, main_sectors FROM v_companies WHERE listing = 'traded'"
```

Dönemler (`--period`, `--periods`) `3 aylık`, `6 aylık`, `9 aylık`, `yıllık` (ya da `1`–`4`, `q1`–`q4`), aralık (`1-3`), virgüllü liste (`3 aylık,yıllık`) veya `tümü` olarak yazılır; büyük/küçük harf ve Türkçe karakterler fark etmez. `items --template` için de harf büyüklüğü önemsizdir (`general`, `GENERAL`).

Okuma komutları `--format table|json|jsonl|csv` alır; çıktı doğrudan başka bir programa, `jq`’ya veya bir tabloya verilebilir. `sql` salt okunur bağlantı kullanır.

Okuma komutları yalnızca yerel veritabanını okur, KAP’a gitmez; veri yoksa ya da eskiyse kendiliğinden indirmez. Önce güncel veri istenirse `--refresh` verilir: komut, okuduğu verinin `update`’teki karşılığını artımlı olarak (yalnızca kayıtlı olandan yenisini) çeker, sonra okur.

| Komut | `--refresh` önce şunu çeker |
| --- | --- |
| `find` | şirket, fon, endeks ve sektör listeleri (7 günden eskiyse) |
| `company`, `financials` | listeler, şirket bildirimleri ve yeni finansal tablolar |
| `news` | listeler, şirket ve fon bildirimleri |
| `search` | bildirimler ve son günlerin bildirim metinleri |
| `calendar` | listeler, beklenen bildirimler ve hak kullanımları |

```console
kapetl financials aselsan --refresh       # önce yeni tabloları çek, sonra göster
```

Python’da aynı seçenek `refresh=True`: `db.news("aselsan", refresh=True)`.

## Kod ile kullanım

Bir yapay zekâ ajanı veya defter (notebook) veriyi üç yoldan alabilir:

- **Python**: `kapetl.Database().financials("ASELSAN")` gibi çağrılar `dict` listesi döndürür (aşağıda).
- **HTTP**: `kapetl serve` salt okunur bir JSON API açar (varsayılan `127.0.0.1:8765`): `/status`, `/sources`, `/find?q=`, `/company?name=`, `/financials?name=&year=&period=&table=`, `/news`, `/calendar`, `/search?q=`, `/sql?q=`. `--live` ile `/latest` de açılır. [İngilizce API kullanım örnekleri](API-USAGE.md).
- **Rust**: `kapetl` kütüphane olarak da kullanılabilir (`kapetl::pipeline`, `kapetl::read`, `kapetl::store`).

### Python

`pip install kapetl`; wheel’ler Linux (x86_64, aarch64, musl), Windows ve macOS için, CPython 3.9 ve sonrası (abi3) içindir, Rust derleyicisi gerekmez.

```python
import kapetl

db = kapetl.Database()            # varsayılan yol: KAPETL_DB ya da kullanıcı veri dizini
db.reference()                    # şirketler, fonlar, sektörler, endeksler
db.update()                       # son bildirimler, detaylar, tablolar

db.find("aselsan")                # isimle ara; numara gerekmez
db.company("ASELSAN")             # özet, sektör, endeksler, işlem durumu
fin = db.financials("ASELSAN", year="2025", period="yıllık")
fin["heading"], fin["rows"][:5]

db.news("THY", days=3)            # son bildirimler
db.calendar(days=30)              # beklenen bildirimler
db.search("temettü")              # tam metin arama
db.latest()                       # canlı akış (ağ)

db.query("SELECT count(*) AS n FROM statement_cells")   # salt okunur SQL
```

Satırlar `dict` listesi olarak döner, bu yüzden pandas'a doğrudan verilebilir: `pandas.DataFrame(db.news())`.

Ağ çağrıları KAP'ı yormamak için istekler arasında `interval` saniye bekler (varsayılan 0,5). Site isteği engellerse `kapetl.BlockedError`, diğer hatalarda `kapetl.KapError` fırlatılır.

#### Ağ olmadan

```python
kapetl.parse_statement(open("tablo.xls", "rb").read())   # KAP finansal tablo dosyası
kapetl.analyse_document(pdf_bytes, file_name="ek.pdf")    # PDF/XLSX/DOCX metni
kapetl.fold("İSTANBUL")                                   # Türkçe büyük/küçük harf katlama
kapetl.api_reference()                                    # bilinen KAP çağrıları
```

#### Komut satırı

`kapetl` komutu Rust ikilisiyle aynıdır: `kapetl build`, `kapetl update`, `kapetl company ASELSAN`, `kapetl financials ASELSAN --format csv`, `kapetl serve`, `kapetl check`. `kapetl --help` hepsini listeler. Python içinden `kapetl.cli(["status"])`.

Uzun süren ağ işleri (`build`, `update`, `reference`, `details`, `latest`, `load_archive`) çalışırken GIL bırakılır; diğer Python iş parçacıkları beklemez.

## Tek tek işler

```console
kapetl statements --company "koç holding,THYAO" --year "son 3" --period yıllık
kapetl statements --index "BIST 30" --year 2025 --period "9 aylık"
kapetl statements --year 2025 --period tümü                  # tüm piyasanın arşivi
kapetl statements --new                                      # tablosu henüz yüklenmemiş yeni finansal raporlar
kapetl items --sector imalat --year 2021-2025 --item "Toplam Varlıklar,Hasılat"
kapetl items --listing "işlem görmeyen" --year 2025 --template FINANCE
kapetl details --company ASELS --class "finansal rapor"
kapetl attachments --ext pdf --dir kap_files
```

Dönem sözcükleri: `3 aylık`, `6 aylık`, `9 aylık`, `yıllık`, `tümü` (ayrıca `q1`–`q4`). Yıllar: `2025`, `2021-2025`, `son 3`. Bildirim sınıfları: `finansal rapor`, `özel durum`, `düzenleyici kurum`, `diğer`, `hak kullanımı`.

### Yalnızca indirme

Kendi ayrıştırıcınızı yazacaksanız dosyalar KAP’tan geldiği gibi kaydedilir, ayrıştırılmaz:

```console
kapetl fetch pdf 1600707 --dir ham              # bildirimin PDF'i
kapetl fetch attachments 1600707 --dir ham      # bildirimin ekleri
kapetl fetch statements --company ASELS --year 2025 --dir ham
kapetl fetch market --year 2025 --period yıllık --dir ham   # pazar arşivi (ZIP)
kapetl statements --archive ham/arsiv.zip       # indirilmiş arşivi sonradan yükle
```

## Tablolar

| Tablo | İçerik |
| --- | --- |
| `companies`, `v_companies` | Şirketler. `v_companies.listing`: `traded` (payları işlem görüyor), `not_traded` (aktif ama payları işlem görmüyor: aracı kurum, yalnız borçlanma aracı ihraççısı vb.), `inactive`. Ana ve alt sektörler de buradadır. |
| `memberships` | Bir şirketin tüm KAP üyelikleri (ör. işlem gören `IGS` ve eski `IGMS` kaydı). |
| `funds`, `company_groups`, `sector_tree`, `subjects`, `statement_items` | Fonlar; endeks, sektör ve pazar üyelikleri; ana/alt sektör ağacı; bildirim konuları; XBRL kalem listeleri. |
| `disclosures`, `disclosure_bodies`, `attachments`, `documents`, `disclosure_search` | Bildirimler, metinleri, ekleri, eklerin çözümlemesi ve FTS5 dizini. |
| `statements`, `statement_lines`, `statement_columns`, `statement_cells` | Finansal tablolar normalize edilmiş biçimde: tablo başına bir kayıt, satır başına bir kayıt (tablo türü, sıra, etiket, dipnot), sütun başlıkları ve hücreler. Ölçek `statements.scale` sütunundadır. |
| `statement_values`, `v_statement_lines`, `v_latest_statements` | Üç tabloyu birleştiren görünümler (tek satırda tablo, satır, sütun, `is_current`, değer). |
| `item_values` | `compareItems` ile çekilen XBRL kalemleri. |
| `expected_filings`, `ca_events` | Beklenen bildirim pencereleri, hak kullanım takvimi. |
| `data_sources` | Her tablonun verisinin geldiği KAP çağrısı (bir kez kaydedilir; `kapetl sources`). |
| `etl_state`, `etl_runs` | Su seviyeleri ve çalışma günlüğü. |

İşlem görmeyen şirketlerin de KAP’a finansal tablo gönderenleri (aracı kurumlar, borçlanma aracı ihraççıları vb.) aynı tablolara yüklenir; `v_companies.listing` ile ayrılır. 0.1 sürümünün geniş `statement_values` tablosuyla oluşturulmuş veritabanları ilk açılışta yeni biçime taşınır.

## Ek dosyalar ve rapor türleri

```console
kapetl attachments --ext pdf,xlsx --dir kap_files --limit 200   # ekleri indir
kapetl documents                    # çevrimdışı çözümle (paralel)
kapetl documents --ocr              # taranmış PDF ve resimleri OCR ile oku (tesseract + pdftoppm)
kapetl sql "SELECT report_type, needs_ocr, fields FROM documents"
```

`documents` her eki yapay zekâdan önce kurallarla işler:

- Dosya türünü içeriğinden tanır: PDF, resim, XLSX, HTML tabanlı XLS, DOCX, ZIP.
- PDF’in metin katmanı olup olmadığını ve sayfaların resim olup olmadığını bulur, metni çıkarır.
- Metni okunamayan, yalnızca resimden oluşan dosyaları `needs_ocr` ile işaretler.
- Bildirim başlığı ve dosya adından rapor türünü belirler. Faaliyet raporu, denetim raporu, kâr payı, genel kurul, portföy dağılım raporu, izahname gibi 17 tür tanınır.
- Bilinen türlerden alan çıkarır: denetim görüşü, pay başına brüt/net kâr payı ve ödeme tarihi, genel kurul tarihi ve türü, portföy dağılım yüzdeleri.

Ek metinleri tam metin aramaya eklenir. OCR için `tesseract` (Türkçe dil paketiyle) ve `pdftoppm` (poppler) kurulu olmalıdır; yoksa dosya işaretli kalır.

## Erişim, WAF ve site değişiklikleri

KAP yalnızca HTTPS ile çalışır (HTTP 302 ile yönlenir; TLS 1.2/1.3). Önünde bir yük dengeleyici ve bot koruması bulunuyor (çerezlerden anlaşılıyor). Yoğun şirket bazlı indirmelerde KAP HTTP 429 döndürdü. `kapetl` bu yüzden:

- İstekleri aralıklı gönderir (varsayılan 0,5 sn, `--interval`; şirket arşivlerinden önce ek 2 sn). Çerezleri tarayıcı gibi saklar. Kendini açıkça tanıtan bir User-Agent kullanır.
- 429 ve 5xx’te artan sürelerle bekler, `Retry-After` başlığına uyar. 403, 429 veya JSON yerine HTML sayfa gelirse açık bir uyarıyla durur. Aynı komut daha sonra kaldığı yerden devam eder.
- Paralel çalıştırılmamalı. Toplu kurulumda `--interval 1` veya daha yüksek bir değer önerilir.

`check` her gün çalıştırılabilir. Kullanılan her çağrıyı bilinen bir girdiyle dener ve yanıtın alanlarını doğrular; bir denetim başarısızsa çıkış kodu 2’dir. `--bundle` sitenin betiklerindeki API yollarını [api-reference.json](rust/crates/cli/api-reference.json) ile karşılaştırır; bilinmeyen bir yol bulunursa çıkış kodu yine 2’dir. Bir denetim `changed` verirse ilgili çağrı ve alan raporda yazar; düzeltme o noktadan yapılır (gerekirse bir yapay zekâ ajanı [skill](.claude/skills/kap-analysis/SKILL.md) ve bu raporla).

Depoda bu denetim [site-watch.yml](.github/workflows/site-watch.yml) ile her gün çalışır. Bir çağrı bozulursa ya da betiklerde bilinmeyen bir API yolu belirirse `site-watch` etiketli tek bir issue açılır (açık olan varsa güncellenir); denetimler yeniden geçince issue kapanır. Yalnızca `blocked` (istek sınırlaması) sonucu site değişikliği sayılmaz. KAP’a istek gönderen tek iş akışı budur; CI çevrimdışıdır.

Zamanlanmış görev örneği (cron):

```console
15 19 * * 1-5  kapetl --db /srv/kap/kap.sqlite --quiet update && kapetl --db /srv/kap/kap.sqlite --quiet check
```

## Kapsam dışı: fon fiyatları ve varlık fiyatları

KAP piyasa fiyatı yayımlamaz. Fon fiyatları, fon büyüklükleri ve portföy dağılımları için kardeş proje **[tefas-cli](https://github.com/develooper1994/tefas-cli)** kullanılır. Hisse, döviz, altın ve diğer varlık fiyatları için olası kaynaklar ve ileride kurulacak hatlar [NOTES-PRICES.md](NOTES-PRICES.md) dosyasında toplanmıştır. Derin temel analiz bu deponun kapsamı dışındadır; `kapetl` veriyi sade ve doğru biçimde sağlar.

Yapay zekâ ajanları için analiz kuralları ve örnek sorgular [.claude/skills/kap-analysis/SKILL.md](.claude/skills/kap-analysis/SKILL.md) dosyasındadır (ölçek, kümülatif dönemler, düzeltmeler, sektör şablonları).

## Geliştirme

```console
cd rust
cargo test --workspace --exclude kapetl-py
cargo clippy --workspace --all-targets -- -D warnings
```

- CI ([ci.yml](.github/workflows/ci.yml)): biçim, clippy, rustdoc, üç işletim sisteminde testler, MSRV 1.89, Python paketi testleri, `cargo-deny` (güvenlik bildirimleri, lisanslar, kaynaklar), `cargo-shear` (kullanılmayan bağımlılıklar), AddressSanitizer, Miri, altı hedefli fuzzing ([rust/fuzz](rust/fuzz)) ve kapsam ölçümü.
- Clippy, varsayılanların üstüne hata yakalayan kurallar da uygular (`rust/Cargo.toml`, `[workspace.lints]`): değeri kesebilen, işaretini ya da hassasiyetini kaybettirebilen sayı dönüşümleri, ondalıklı sayı eşitliği, unutulmuş `dbg!`/`todo!`; `unsafe` kod yasak. Gerekçeli istisna kodda `#[expect(lint, reason = "...")]` ile yazılır.
- Haftalık mutasyon testi ([mutants.yml](.github/workflows/mutants.yml), `cargo-mutants`): kodu küçük değişikliklerle bozup testlerin fark edip etmediğine bakar; fark edilmeyenler test eksiklerini gösterir. Yalnızca rapordur (iş özeti ve yapıt), derlemeyi kırmızıya çevirmez. Yerelde: `cargo install cargo-mutants && cargo mutants -p kapetl-parse`.
- OpenSSF Scorecard ([scorecard.yml](.github/workflows/scorecard.yml)): haftalık ve `dev`’e her push’ta deponun tedarik zinciri uygulamalarını (sabitlenmiş eylemler, belirteç izinleri, dal koruması, fuzzing …) puanlar; sonuç README rozetinde ve GitHub’da Security → Code scanning altında.
- Dallar: geliştirme `dev` dalında toplanır; özellik dalları ondan açılır ve PR ile `dev`’e squash ile birleşir. `main` yalnızca yayımlanan durumu taşır: sürüm zamanı `dev` → `main` PR’ı **merge commit** ile (squash değil, yoksa iki dalın geçmişi ayrışır) birleştirilir ve etiket `main`’den atılır. Acil yama `main`’e gider ve hemen `dev`’e geri birleştirilir. CI her PR’da ve iki dala her push’ta çalışır. Bu düzenin depo ayarlarını (varsayılan dal `dev`, iki dal için PR ve yeşil CI zorunluluğu, `dev`’de yalnızca squash, `main`’de yalnızca merge commit) bir yönetici [scripts/github-settings.sh](scripts/github-settings.sh) ile bir kez uygular.
- Sürüm ([release.yml](.github/workflows/release.yml)): `v*` etiketi beş hedef için ikili, Python wheel’leri ve sdist üretip GitHub sürümüne ekler; ayrıntılar aşağıdaki “Sürümleme” bölümünde.
- Performans ölçümleri ve öğrenilenler: [PROFILING.md](PROFILING.md). Fikirler ve yol haritası: [IDEAS.md](IDEAS.md).

## Sürümleme

Sürüm numaraları [Anlamsal Sürümleme](https://semver.org/lang/tr/) (`MAJOR.MINOR.PATCH`, ön sürümler `-rc.1` gibi) kurallarını izler; 1.0’a kadar kırıcı değişiklikler MINOR numarayı artırır. Tek kaynak `rust/Cargo.toml` içindeki `[workspace.package] version` alanıdır: tüm crate’ler onu devralır, Python paketi maturin aracılığıyla aynı numarayı alır (`0.3.0-rc.1` PyPI’de `0.3.0rc1` olur), `kapetl.__version__` ve `User-Agent` derleme sırasında ondan üretilir. Değişiklikler [CHANGELOG.md](CHANGELOG.md) dosyasının `[Unreleased]` bölümüne yazılır.

Yeni sürüm:

1. `dev` üzerinde `scripts/version.sh bump 0.3.0`: sürümü, yol bağımlılıklarını ve `Cargo.lock`’u günceller, `[Unreleased]` bölümünü `[0.3.0] - tarih` yapar. Bunu `dev`’e bir PR ile birleştirin.
2. `dev` → `main` için “Release v0.3.0” başlıklı bir PR açın; CI `scripts/version.sh check` ile tutarlılığı denetler. Merge commit ile birleştirin.
3. Gerisi otomatik: `main`’e gelen push’ta sürümün `v0.3.0` etiketi yoksa [release.yml](.github/workflows/release.yml) ikilileri, wheel’leri ve sdist’i derler, ardından etiketi ve GitHub sürümünü o commit üzerinde oluşturur ve (ayarlıysa) PyPI ile crates.io’ya yayımlar. Derleme başarısız olursa etiket oluşmaz; düzeltme `main`’e geldiğinde yeniden dener. Sürümü zaten etiketli olan bir push hiçbir şey yayımlamaz. Etiketi elle göndermek (`git tag -a v0.3.0 -m v0.3.0 && git push origin v0.3.0`) de aynı işi yapar.

1.0’a giden aşamalar, her birinin işleri ve çıkış koşulları [ROADMAP.md](ROADMAP.md) dosyasındadır: v0.2.0 ilk yayın, v0.3.0 arayüz gözden geçirmesi (son kırıcı değişiklikler), sağlamlık ve belgeler (ayrı bir v0.4.0 olmadan), ardından v1.0.0-rc.1 ve v1.0.0. 1.0’dan sonra kırıcı değişiklik 2.0 demektir.

Yayın işi ([release.yml](.github/workflows/release.yml)) etiketin sürümle eşleştiğini denetler, ikilileri, wheel’leri ve sdist’i üretir, notları CHANGELOG’dan alan GitHub sürümünü yayımlar (`-` içeren sürümler ön sürüm olarak işaretlenir). PyPI yayını için PyPI’de bu iş akışına güvenilir yayıncı tanımı, depoda `pypi` ortamı ve `PUBLISH_PYPI=true` değişkeni; crates.io için `crates-io` ortamında `CARGO_REGISTRY_TOKEN` sırrı ve `PUBLISH_CRATES=true` değişkeni gerekir. İş akışı elle (`workflow_dispatch`) çalıştırıldığında her şeyi derler ama yayımlamaz.

## Kararlılık

1.0 ile birlikte aşağıdaki arayüzler Anlamsal Sürümleme sözü kapsamına girer: kaldırma, yeniden adlandırma veya anlam değişikliği yalnızca MAJOR sürümde yapılır; ekleme MINOR sürümde gelir. 1.0’a kadar MINOR sürümler de bunları değiştirebilir; her değişiklik [CHANGELOG.md](CHANGELOG.md) dosyasında yazılır.

- **Komut satırı:** komutlar, seçenekler, seçenek değerleri ve varsayılanlar, çıkış kodları (0 başarılı, 1 hata, 2 kullanım hatası ya da başarısız `check`). Yardım metinleri ve tablo biçimindeki çıktının görünümü kapsam dışıdır; betikler `--format json|jsonl|csv` kullanmalıdır.
- **Veritabanı:** tablolar, sütunlar ve `v_*` görünümleri. Şemanın sürümü `PRAGMA user_version` içinde tutulur; eski veritabanları açılışta yeni şemaya taşınır, daha yeni bir `kapetl`’in oluşturduğu veritabanı ise değiştirilmeden reddedilir. `raw` gibi KAP’ın ham yanıtını saklayan sütunların içeriği KAP’a bağlıdır.
- **Python API:** `kapetl` modülünün `__all__` içindeki adları, `Database` metotları ve parametreleri ([_kapetl.pyi](rust/crates/py/python/kapetl/_kapetl.pyi)).
- **JSON çıktısı:** `company`, `financials`, `news`, `calendar`, `find`, `search`, `status` ve `sources` komutlarının `--format json|jsonl|csv` çıktısındaki alan adları ve değer türleri; aynı veriyi döndüren Python `Database` metotları. `financials` satırlarındaki dönem sütunlarının adları (`Cari Dönem 01.01.2025 - 31.12.2025` gibi) tablonun kendi başlıklarından gelir ve veriye bağlıdır.
- **Yerel HTTP API (`serve`):** uç noktaların yolları, parametreleri ve yanıtların alanları (yanıtlar yukarıdaki JSON çıktısıyla aynıdır; `/v1/capabilities` kendi sürümünü taşır).
- **Ortam:** `KAPETL_DB` değişkeni ve varsayılan veritabanı yolu (`<veri klasörü>/kapetl/kap.sqlite`).

KAP’tan gelen saatler ve tarihler (`publish_time`, `start_date`, `event_date` gibi) Türkiye yerel saatiyle, ofsetsiz ISO metin olarak saklanır (`2026-12-04 10:00:00`, `2026-12-04`). `kapetl`’in kendi kayıt zamanları (`updated_at`, `loaded_at`, `detail_loaded_at`, `analysed_at`, `etl_runs.started_at`/`finished_at`, `status` çıktısındaki çalıştırma zamanları) UTC’dir ve ofsetle yazılır (`2026-12-04 07:00:00+00:00`).

Rust kütüphane crate’leri (`kapetl-types`, `-parse`, `-net`, `-store`, `-documents` ve `kapetl` crate’inin kütüphane kısmı) bu araçlara hizmet eder ve her sürümde değişebilir. Her arayüz için bir anlık görüntü testi vardır ([CLI](rust/crates/cli/tests/cli_surface.rs), [şema](rust/crates/store/tests/schema.rs), [JSON çıktısı ve `serve`](rust/crates/cli/tests/output_surface.rs), [Python](rust/crates/py/tests/test_api_surface.py)); bir değişiklik bu testleri bilerek güncellemeden CI’dan geçmez.

**Kullanımdan kaldırma:** 1.0’dan sonra kaldırılacak bir komut, seçenek, sütun ya da Python adı önce bir MINOR sürümde CHANGELOG’da “Kullanımdan kalkacak” başlığı altında ve kullanıldığında stderr’e yazılan bir uyarıyla işaretlenir; en erken bir sonraki MAJOR sürümde kaldırılır. Yeniden adlandırmalarda eski ad o zamana kadar takma ad olarak çalışır.

KAP’ın kendisi resmî bir API sözü vermez: site değiştiğinde ilgili çağrı bir yama sürümüyle düzeltilir (bkz. “Erişim, WAF ve site değişiklikleri”).

## Kullanım koşulları

`kapetl` KAP’ın herkese açık sayfalarının kullandığı istekleri, bir tarayıcının göndereceğinden daha seyrek gönderir; giriş gerektiren ya da ücretli veri servislerine erişmez. KAP içeriğinin kullanımı ve yeniden dağıtımı KAP’ın kullanım koşullarına tabidir; oluşturduğunuz veritabanını ya da bildirim eklerini yeniden yayımlamadan önce bu koşulları kendiniz değerlendirin. Bu proje KAP, MKK veya Borsa İstanbul ile bağlantılı değildir ve verinin doğruluğu için güvence vermez; yatırım kararları için kaynağın kendisine bakın.

## İnceleme kayıtları

- [API başvurusu](API.md) ve [api-reference.json](rust/crates/cli/api-reference.json) sitenin kullandığı tüm okuma isteklerini, gövde örneklerini ve doğrulama durumunu listeler.
- [Kapsam haritası](KAPSAM.md) şirket ve fon ekranlarını, finansal tabloları, hak kullanımlarını ve KAP’ın abonelikli veri servisini açıklar.
- [Pilot ve doğrulamalar](PILOT.md) örnek girdileri, tarayıcı sonuçlarını, HTTP kontrollerini ve `api-anything` şirket arama tarifini içerir.

## Notlar

- Site Next.js ile yapılmış. API yolları istemci paketindeki bir sabit tablosunda toplanıyor.
- Sayfa kaynağında kullanıcı verisi toplayan `market-data-tracker.js` adlı bir izleme betiği yükleniyor. API istekleri bu betiğe ihtiyaç duymaz.

Lisans: [MIT](LICENSE).
