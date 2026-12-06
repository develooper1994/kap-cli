# Fikirler ve yol haritası

Yapılması düşünülen işler. Öncelik sırası yaklaşık; her biri ayrı bir değişiklik olarak ele alınabilir.

Her maddenin sonunda **Veri:** notu, işin yalnızca KAP verisiyle yapılıp yapılamayacağını söyler. Fon fiyatı, büyüklüğü ve yatırımcı sayısı [tefas-cli](https://github.com/develooper1994/tefas-cli) projesinden, pay fiyatı, kur ve enflasyon gibi diğer piyasa verileri [NOTES-PRICES.md](NOTES-PRICES.md) dosyasındaki kaynaklardan gelir; bu depo onları çekmez.

## Yapay zekâ ve kod ile kullanım

- **MCP sunucusu.** `kapetl mcp` alt komutu: `find`, `company`, `financials`, `news`, `calendar`, `search`, `sql` araçlarını Model Context Protocol üzerinden (stdio) sunsun. `serve` ile aynı salt okunur okuma katmanını kullanır; ağa çıkmaz, yalnızca yerel veritabanını okur, ajanlar kurulum yapmadan sorgular. Araç açıklamalarına `schema --for-llm` özeti eklenir; Python paketinden de (`python -m kapetl mcp`) başlatılabilir. **Veri:** yalnızca KAP.
- **Doğal dille tarama.** “BIST 100’de son dört çeyrekte net kârı artan, borç/özkaynak oranı düşen şirketler” gibi bir cümleyi sorguya çevirmek. İki katman: önce elle yazılabilen küçük bir tarama dili (`kapetl screen "endeks=XU100 net_kar_artis>=4c borc_ozkaynak<1"`), sonra bir dil modelinin cümleyi bu dile ya da `v_ratios` üzerinde salt okunur SQL’e çevirmesi. Hazır oranlar görünümüne ve şema özetine dayanır; sonuç her zaman çalıştırılan sorguyla birlikte gösterilir. **Veri:** bilanço ve gelir tablosu taramaları için yalnızca KAP; F/K, PD/DD gibi fiyatlı ölçütler için NOTES-PRICES.
- **Hazır oranlar görünümü.** `v_ratios`: cari oran, net kâr marjı, özkaynak oranı, borç/özkaynak gibi oranlar, kümülatif dönemlerden çeyreklik ve son 12 ay değerleri. Şablon farkları (banka, sigorta) ayrı görünümlerde.
- **XBRL kalem eşlemesi.** `statement_lines.label` ile `statement_items` arasında kalıcı bir eşleme tablosu; etiket değişse de aynı kalem aynı kimlikle sorgulanır.
- **Python’da GIL bırakma.** Uzun ağ ve ayrıştırma çağrılarında `py.allow_threads`; defterde arka planda güncelleme yapılabilsin.
- **Arrow / Polars çıktısı.** `Database.query_arrow()` ve `--format parquet`; büyük sorgular sıfır kopyayla pandas/polars’a geçsin.
- **Doğal dilden SQL için şema özeti.** `kapetl schema --for-llm`: tablo açıklamaları, örnek satırlar ve tuzaklar (ölçek, kümülatif dönem) tek metinde.

## Arayüzler ve dağıtım

- **pip ile kurulum.** Paket hazır: `rust/crates/py` (maturin, abi3-py39) `kapetl` adıyla hem Python modülünü hem `kapetl` komutunu kuruyor; sürüm iş akışı Linux, Windows ve macOS tekerlekleri üretiyor. Eksik olan yayın: PyPI’de güvenilir yayıncı (trusted publishing) tanımı, depoda `pypi` ortamı ve `vars.PUBLISH_PYPI = true`; ardından bir etiketle (README, “Sürümleme”) `pip install kapetl` çalışır. README’deki kurulum tablosu o zaman güncellenir. **Veri:** yok (paketleme).
- **Terminal paneli (TUI).** `kapetl tui`: solda şirket/fon arama (`find`), sağda sekmeler hâlinde özet (`company`), tablolar (`financials`), bildirimler (`news`) ve takvim (`calendar`). `ratatui` ile, `serve` ve MCP ile aynı okuma katmanı üzerinde; çevrimdışı çalışır, isteğe bağlı bir tuşla `latest` çağırır. **Veri:** yalnızca KAP.
- **WASM veya tarayıcı eklentisi.** `kapetl-parse` ve `kapetl-documents` saf Rust olduğundan `wasm32` hedefine derlenebilir; `rusqlite` de wasm’da (`sqlite-wasm-rs`) çalışıyor. İki kullanım: (1) tarayıcıda açılan, indirilmiş bir anlık görüntü veritabanını sorgulayan statik bir sayfa; (2) kap.org.tr’de bir bildirim açıkken o şirketin özetini ve tablolarını yerel veritabanından yan panelde gösteren eklenti. Eklenti KAP’a kendi isteğini göndermez, yalnızca kullanıcının zaten açtığı sayfayı okur. **Veri:** yalnızca KAP.

## Analiz

- **Zaman makinesi.** `--as-of 2024-05-15` seçeneği: `company`, `financials`, `items` ve `sql` görünümleri yalnızca o tarihte yayımlanmış olan veriyi görsün (yayım zamanı `publish_time`, düzeltilmiş tablolarda o tarihteki sürüm). Geriye dönük testlerde ileriyi görme hatasını (look-ahead bias) önler. Bildirim farkları maddesindeki sürüm geçmişine dayanır. **Veri:** yalnızca KAP; aynı tarihteki fiyatla karşılaştırma için NOTES-PRICES.
- **Varlık röntgeni.** Bir fonun içini, bir payın da hangi fonlarda olduğunu göstermek. Fonların portföy dağılım raporları zaten `documents` tablosunda çözümleniyor (`fields.items`); bunlardan `fund_holdings` (fon, dönem, varlık, yüzde) tablosu ve `kapetl xray <kod>` komutu. Pay için ters yön: “bu payı tutan fonlar ve ağırlıkları”. **Veri:** yüzdeler KAP’tan; TL tutar, fon büyüklüğü ve yatırımcı sayısı için tefas-cli.
- **Gerçek getiri.** Bir pay ya da fon için nominal getiriyi enflasyon (TÜFE), kur (USD/EUR, altın) ve temettüyle düzeltilmiş getiriye çevirmek; “TL’de %80, enflasyona göre %−5”. Temettü ve bedelsiz olayları KAP’tan (`ca_events`, hak kullanımlarından fiyat düzeltme katsayıları maddesi) gelir. **Veri:** pay fiyatı, TÜFE ve kur için NOTES-PRICES (TCMB, TÜİK); fon fiyatı için tefas-cli.
- **Para akışı haritası.** Fonlardaki para giriş-çıkışının hangi sektöre ve paya yöneldiğini dönem dönem göstermek: fon büyüklüğü ve pay sayısı değişimi × varlık röntgenindeki dağılım, sektörler `sector_tree`’den. Çıktı sektör × dönem tablosu ve basit bir ısı haritası (HTML). **Veri:** dağılım ve sektörler KAP’tan; fon büyüklüğü, pay sayısı ve fiyat için tefas-cli, pay fiyatları için NOTES-PRICES.
- **Mezarlık raporu.** Artık listede olmayanların dökümü: işlem sırasından çıkarılan, birleşen, tasfiye olan şirketler ve kapanan fonlar; ne zaman, hangi bildirimle. Bunun için `reference` her çalıştığında kaybolan kayıtlar silinmek yerine `listed_until` ile işaretlenir; ilgili bildirimler sınıf ve başlıktan bulunur. Taramalarda hayatta kalan yanlılığını (survivorship bias) görünür kılar. **Veri:** yalnızca KAP; kapanmadan önceki performans için NOTES-PRICES ve tefas-cli.
- **Açık veri seti.** Veritabanının düzenli yayımlanan bir sürümü: tablo başına Parquet dosyaları ve tek dosyalık SQLite, `data_sources` ile kaynak kaydı, sürüm notu ve şema açıklaması; GitHub Releases ya da Hugging Face/Kaggle üzerinde. Anlık görüntü dağıtımı ve Arrow/Parquet çıktısı maddelerine dayanır. Yayından önce KAP kullanım koşullarının yeniden dağıtıma izin verdiği kısım netleştirilmeli; bildirim ekleri (PDF) gibi üçüncü kişi belgeleri sete konmaz. **Veri:** yalnızca KAP.

## Veri

- **Fiyat ve fon hatları.** Fonlar için [tefas-cli](https://github.com/develooper1994/tefas-cli), diğer varlıklar için [NOTES-PRICES.md](NOTES-PRICES.md). Ortak anahtarlarla (`stock_code`, fon kodu, tarih) aynı veritabanına bağlanacak.
- **Hak kullanımlarından fiyat düzeltme katsayıları.** Bedelli/bedelsiz sermaye artırımı ve temettü bildirimlerinden düzeltme tablosu.
- **Bildirim farkları.** Düzeltilmiş finansal tabloların önceki sürümle satır satır farkı (`v_statement_revisions`).
- **İngilizce bildirimler.** `--lang en` ile çekilen metinlerin Türkçeleriyle eşlenmesi.
- **Genel kurul ve temettü takvimi.** `documents.fields` içinden çıkarılan tarihlerin takvim görünümüne eklenmesi.

## İşletim

- **Zamanlanmış güncelleme.** `kapetl daemon --at 19:15`: işlem günlerinde `update` ve `check`, hata olursa çıkış kodu ve isteğe bağlı bildirim (webhook). Windows Görev Zamanlayıcı ve systemd timer örnekleri.
- **Anlık görüntü dağıtımı.** Günlük veritabanının sıkıştırılmış kopyası (zstd) ve fark dosyaları; herkes KAP’a yük bindirmeden aynı veriyi indirebilsin.
- **Site değişikliği bekçisi.** Günde bir kez çalışan zamanlanmış iş akışı `kapetl check --bundle` çalıştırır; çıkış kodu 2 olduğunda (bir çağrı bozuldu ya da sitenin betiklerinde bilinmeyen API yolları belirdi) tek bir GitHub issue açar veya mevcut olanı günceller: hangi çağrı, hangi hata, yeni ve kaybolan yollar. Sorun geçince issue kendiliğinden kapanır. CI çevrimdışı kalır; KAP’a giden tek iş budur ve olağan istek aralığıyla, olağan kullanıcı ajanıyla çalışır. **Veri:** yalnızca KAP.

## Bildirim ve izleme

Üçü de zamanlanmış güncellemeye (`daemon`) ve aynı bildirim kanallarına (webhook, e-posta, masaüstü) dayanır; kurallar yerel bir dosyada (`watch.toml`) durur.

- **Haftalık bülten.** Haftanın özeti tek bir Markdown/HTML sayfası ya da e-posta: izleme listesindeki şirketlerin bildirimleri sınıfa göre, gelecek hafta beklenen finansal raporlar (`calendar`), temettü ve sermaye artırımı tarihleri (`ca_events`), düzeltilmiş tablolar. `kapetl digest --week` ile `news` ve `calendar` sorgularından üretilir. **Veri:** yalnızca KAP; isteğe bağlı fon bölümü (getiri, büyüklük) için tefas-cli.
- **Varlık nöbetçisi.** Tek bir pay ya da fon için kurallar: “özel durum açıklaması geldiğinde”, “beklenen rapor süresi geçtiği hâlde gelmediğinde” (`expected` ile gelen bildirimlerin karşılaştırması), “bildirim metninde *birleşme* geçtiğinde” (`search`). Her yeni bildirim bir kez değerlendirilir; tetiklenen kural kaydedilir. **Veri:** yalnızca KAP; fiyat eşikleri için NOTES-PRICES ve tefas-cli.
- **Portföy alarmı.** Kullanıcının portföy dosyası (kod, adet ya da ağırlık) üzerinden toplu görünüm: portföydeki varlıkların bildirimleri ağırlığa göre sıralı, yaklaşan hak kullanım tarihleri, fonların portföy dağılımında portföyle çakışan değişiklikler (varlık röntgeni). Nöbetçiden farkı kuralların varlık başına değil portföy düzeyinde olması (“portföyün %20’sinden fazlasını etkileyen”). **Veri:** bildirim ve takvim KAP’tan; değer ve ağırlık hesabı için pay fiyatları (NOTES-PRICES) ve fon fiyatları (tefas-cli).

## Performans

Ölçümler ve öğrenilenler [PROFILING.md](PROFILING.md) dosyasında.

- **PGO.** tefas-cli’deki gibi bir `xtask pgo`: arşiv yüklemesini eğitim girdisi olarak çalıştırıp `cargo pgo` ile yeniden derlesin. Beklenti: ayrıştırmada %5–15.
- **criterion ölçümleri.** XLS ayrıştırıcısı, Java byte[] sarmalayıcısı, Türkçe katlama (`fold`) ve belge çözümlemesi için `benches/`; CI’da gerileme karşılaştırması.
- **Ayrıştırıcıda ayırmaları azaltmak.** Hücre metinleri için `Cow<str>` ve yeniden kullanılan tamponlar; `memchr` ile etiket taraması.
- **Ekler için mmap.** Büyük PDF ve ZIP dosyalarında kopyasız okuma.
- **SQLite ayarları.** `page_size = 8192` ve `WITHOUT ROWID` tablolar için ölçüm; yükleme sırasında `synchronous = OFF`, sonunda `NORMAL`.

## Denetim ve güvenlik

- Fuzz derlemlerini (corpus) depoda saklamak ve OSS-Fuzz başvurusu.
- `cargo-semver-checks` ile kütüphane API kırılmalarının sürüm öncesi yakalanması.
- Sürüm ikilileri için SLSA kaynak kanıtı (`actions/attest-build-provenance`) ve SBOM (`cargo cyclonedx`).
- `cargo-mutants` ile testlerin gerçekten hata yakaladığının ölçülmesi.
