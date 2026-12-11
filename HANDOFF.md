# Devir notu (handoff): kap-cli 1.0 hazırlığı

Bu dosya, işi yarıda bırakan oturumun yerine geçecek ajan için bir başlangıç istemidir. Kullanıcıyla Türkçe konuş.

## Görev

Kullanıcı “v1.0.0 olması için ne gerekiyorsa tamamla” dedi. Plan ve durum [ROADMAP.md](ROADMAP.md) dosyasında; kararlılık sözü README’nin “Kararlılık” bölümünde; sürüm akışı README “Sürümleme” ve `scripts/version.sh`.

## Kurallar (kullanıcının ve deponun)

- Yalnızca `claude/ecstatic-cray-g8t829` dalında çalış, oraya push et; PR’ı **`dev`** dalına aç, CI yeşil olunca squash ile birleştir (kullanıcı “kalan işlerin tamamını sen yap” dedi). `main` yalnızca sürümlerde `dev` → `main` PR’ı ile (merge commit) değişir; bunu kullanıcı istemeden yapma (README, “Geliştirme”).
- Commit mesajlarının sonuna kullanıcının istediği `Co-Authored-By` ve `Claude-Session` satırlarını ekle (önceki commit’lere bak).
- `-D warnings` korunur, testler devre dışı bırakılmaz. CI çevrimdışıdır; kap.org.tr’ye saldırı benzeri istek (SQL enjeksiyonu kalıbı, tarayıcı/scanner User-Agent) gönderme. KAP’a istek atan tek iş akışı `site-watch.yml`.
- Fon fiyatları bu deponun değil kardeş proje tefas-cli’nin konusu.
- Ortamın vekil sunucusu etiket gönderimini ve dal silmeyi engelliyor (403). Etiket gerekmez: `main`’e etiketsiz bir sürüm gelince `release.yml` etiketi ve sürümü kendisi oluşturur. Kullanıcı tam otomasyon istedi (11 Aralık 2026): `dev` PR’ları ve `dev` → `main` sürüm PR’ı CI yeşil olunca birleştirilir.
- Uzak dalda eski, squash ile birleşmiş commit’ler kalabilir; push reddedilirse `git fetch origin claude/ecstatic-cray-g8t829 && git merge --no-edit -X ours FETCH_HEAD` (içerik zaten `dev`’de), force-push yok.

## Durum (11 Aralık 2026 itibarıyla)

Yayımlananlar: v0.2.0 ve v0.3.0 etiketli, GitHub sürümleri ikili ve wheel’leriyle tam. `scripts/version.sh check` main’de 0.3.0 için tutarlı. Şema 0.3.0’dan beri değişmedi (`SCHEMA_VERSION = 1`).

Main’de, 0.3.0’dan sonra (CHANGELOG’da “Unreleased”):

- #23 `--refresh`: okuma komutları önce ilgili veriyi KAP’tan artımlı çeker; Python’da `refresh=False`; `Pipeline::refresh(Refresh)`.
- #24 `kapetl query disclosures` ve `serve --local` altında `GET /v1/datasets/disclosures` (salt okunur yerel bildirim sözleşmesi).
- #25 `status --local` ve `GET /v1/status`: arşivi değiştirmeden durum.
- #26, #29 `update`/`backfill disclosures` makbuzları; son başarılı yüklemenin kaydı.
- #27, #28 [API-USAGE.md](API-USAGE.md) ve [docs/openapi.yml](docs/openapi.yml).
- #30 kurulu wheel için çevrimdışı duman testi.

Main’in son commit’inde CI tamamen yeşil. `site-watch` 7 Aralık’tan beri her gün başarılı çalışıyor, açık issue yok.

**1.0.0-rc.1 hazırlandı (11 Aralık 2026).** PR #23’teki etiket beklemesini kullanıcı kaldırdı ve ayrı bir v0.4.0 olmadan doğrudan `1.0.0-rc.1`’e geçilmesini kabul etti. Sürüm `dev`’de 1.0.0-rc.1; `dev` → `main` PR’ı birleşince `release.yml` `v1.0.0-rc.1` etiketini ve ön sürümü kendisi oluşturur. `--refresh` bu depoda kalır; ayrı, yalnızca çevrimdışı sorgu katmanı onu tekrarlamaz.

Kalanlar (ROADMAP Aşama 2–3):

- `site-watch`’ın en az 4 hafta izlenmesi (başlangıç 7 Aralık 2026; en erken 4 Ocak 2027).
- PyPI ve crates.io ayarları (kullanıcı); ikisi de henüz 404.
- Kullanıcı onayıyla bir kez sıfırdan `kapetl build` ölçümü (`--interval 1`), sonuçları PROFILING.md’ye.
- `1.0.0`: rc.1 etiketinden en az iki hafta sonra, `site-watch` dört haftasını doldurunca (en erken 4 Ocak 2027) ve kırıcı bir bulgu yoksa `scripts/version.sh bump 1.0.0`. Kırıcı bulgu çıkarsa düzeltme, `rc.2`, süre baştan.

Bu dal her PR’dan önce `dev` ile birleştirilmeli (`git merge origin/dev`); `dev`’e başka PR’lar da birleşiyor ve eski dal içeriği onları geri alabilir. PR açmadan önce `git diff --stat origin/dev` yalnızca bu işin dosyalarını göstermeli.

## Yerel denetimler

```bash
cd rust && cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings
cd rust && cargo test --workspace --exclude kapetl-py --locked
scripts/version.sh check
```

Python testleri için bir venv’de `pip install "./rust/crates/py[test]"` ve `python -m pytest -q rust/crates/py/tests`.
