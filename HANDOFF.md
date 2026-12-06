# Devir notu (handoff): kap-cli 1.0 hazırlığı

Bu dosya, işi yarıda bırakan oturumun yerine geçecek ajan için bir başlangıç istemidir. Kullanıcıyla Türkçe konuş.

## Görev

Kullanıcı “v1.0.0 olması için ne gerekiyorsa tamamla” dedi. Plan ve durum [ROADMAP.md](ROADMAP.md) dosyasında; kararlılık sözü README’nin “Kararlılık” bölümünde; sürüm akışı README “Sürümleme” ve `scripts/version.sh`.

## Kurallar (kullanıcının ve deponun)

- Yalnızca `claude/ecstatic-cray-g8t829` dalında çalış, oraya push et; PR aç, CI yeşil olunca squash ile birleştir (kullanıcı “kalan işlerin tamamını sen yap” dedi).
- Commit mesajlarının sonuna kullanıcının istediği `Co-Authored-By` ve `Claude-Session` satırlarını ekle (önceki commit’lere bak).
- `-D warnings` korunur, testler devre dışı bırakılmaz. CI çevrimdışıdır; kap.org.tr’ye saldırı benzeri istek (SQL enjeksiyonu kalıbı, tarayıcı/scanner User-Agent) gönderme. KAP’a istek atan tek iş akışı `site-watch.yml`.
- Fon fiyatları bu deponun değil kardeş proje tefas-cli’nin konusu.
- Ortamın vekil sunucusu etiket gönderimini ve dal silmeyi engelliyor (403): etiketleri kullanıcı gönderir, komutu ona yaz.
- Uzak dalda eski, squash ile birleşmiş commit’ler kalabilir; push reddedilirse `git fetch origin claude/ecstatic-cray-g8t829 && git merge --no-edit -X ours FETCH_HEAD` (içerik zaten main’de), force-push yok.

## Durum (bu dosyanın son güncellemesi itibarıyla)

Main’de olanlar: v0.2.0 etiketi ve GitHub sürümü; şema sürümü (`SCHEMA_VERSION = 1`, `PRAGMA user_version`); CLI / şema / Python API anlık görüntü testleri; `site-watch`; Aşama 1 bulgularının çoğu (ROADMAP’teki tablo).

Main’de ayrıca: v0.3.0 (PR #22, birleşti; etiketi kullanıcı gönderecek) ve `--refresh` (PR #23, birleşti): okuma komutlarına `--refresh`, Python’da `refresh=False`; `Pipeline::refresh(Refresh)` `update`’in ilgili parçasını çalıştırır. CHANGELOG’da “Unreleased” altında.

**Kararlı etiketler beklemede.** Kullanıcının hesabından PR #23’e yazılan koordinasyon notu: TEFAS/KAP ortak veri erişimi tasarımı tefas-cli issue #22’de; ortak sözleşme ve KAP’ın sürüm kapıları karşılanana kadar kararlı etiketleme (v0.4.0, 1.0) beklemede. Kullanıcı açıkça istemedikçe sürüm artırma ya da etiket hazırlığı yapma; v0.3.0 etiketini göndermek için de kullanıcının onayını bekle. `--refresh` bu depoda kalır; ayrı, yalnızca çevrimdışı bir sorgu katmanı onu tekrarlamayacak.

Sonraki aşamalar (ROADMAP): Aşama 2’de kalan, zamana ve kullanıcıya bağlı işler: `site-watch`’ın 4 hafta izlenmesi, kullanıcı onayıyla bir kez sıfırdan `kapetl build` ölçümü, PyPI/crates.io ayarları (kullanıcı). Sonra `1.0.0-rc.1`, iki hafta, `1.0.0`.

## Yerel denetimler

```bash
cd rust && cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings
cd rust && cargo test --workspace --exclude kapetl-py --locked
scripts/version.sh check
```

Python testleri için bir venv’de `pip install "./rust/crates/py[test]"` ve `python -m pytest -q rust/crates/py/tests`.
