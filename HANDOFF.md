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

Bu daldaki (henüz PR’sız olabilir) işler:

1. `rust/crates/cli/tests/output_surface.rs` + `tests/snapshots/output.txt`: okuma komutlarının JSON alan adları/türleri ve `serve` uç noktaları için anlık görüntü testi. **Bitti, yerelde geçiyor.**
2. README “Kararlılık”: dört kapsam kararı önerildiği gibi kabul edildi (serve API, okuma komutlarının JSON çıktısı, `KAPETL_DB` ve varsayılan yol kapsamda; `raw` sütunlarının içeriği KAP’a bağlı). Ayrıca: saatler Türkiye yerel saati (ofsetsiz ISO metin), `financials` satırlarındaki dönem sütunlarının adları tablodaki başlıklardan gelir.
3. Şema gözden geçirmesi: değişiklik yok, “olduğu gibi kalıyor” diye ROADMAP’e işlenir (`expected_filings.year` TEXT: fon kurallarında yıl yok; `code` sütunu şirket ve fon kodunu birlikte taşıdığı için `stock_code` değil).
4. 0.2 veritabanı taşıma testi (numarasız, tam şemalı, veri dolu) `rust/crates/store/tests/schema.rs` içine.
5. ROADMAP Aşama 1 tablosunu ve CHANGELOG `[Unreleased]` bölümünü güncellemek; `scripts/version.sh bump 0.3.0`.
6. PR, CI, birleştirme; kullanıcıya `git tag -a v0.3.0 -m v0.3.0 origin/main && git push origin v0.3.0` komutunu yazmak.

Sonraki aşamalar (ROADMAP): Aşama 2’de kalan, zamana ve kullanıcıya bağlı işler: `site-watch`’ın 4 hafta izlenmesi, kullanıcı onayıyla bir kez sıfırdan `kapetl build` ölçümü, PyPI/crates.io ayarları (kullanıcı). Sonra `1.0.0-rc.1`, iki hafta, `1.0.0`.

## Yerel denetimler

```bash
cd rust && cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings
cd rust && cargo test --workspace --exclude kapetl-py --locked
scripts/version.sh check
```

Python testleri için bir venv’de `pip install "./rust/crates/py[test]"` ve `python -m pytest -q rust/crates/py/tests`.
