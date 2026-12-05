# kap-cli
Data collector from kap website

## Kullanım

`kap.py` KAP’ın herkese açık web arayüzünden şirket arar, tarih aralığındaki bildirimleri listeler ve seçilen bildirimin eklerini indirir. Python 3.8 veya üzeri ve standart kütüphane yeterlidir. Komutlar UTF-8 JSON üretir.

```console
python kap.py search ASELSAN
python kap.py list 4028e4a1413b7ef401413bc2251e0047 2026-05-04 2026-05-04
python kap.py detail 1600707
python kap.py detail 1600707 --body
python kap.py attachment 4028328c9d7b22d3019df32754b0107d aselsan-tr.pdf
```

`list` için arama sonucundaki `mkkMemberOid`, `detail` için listedeki `disclosureIndex` kullanılır. Varsayılan detay çıktısı özet ve ek bağlantılarını içerir. Bildirimin tam metni gerektiğinde `--body` eklenir.

`attachment` için ekin `objId` değerini ve yeni dosyanın yolunu verin. Mevcut bir dosya seçilirse komut hata döndürür. Çevrimdışı testler için depo kökünde `python -m unittest -v` çalıştırın.

## İnceleme kayıtları

- [API başvurusu](API.md) ve [api-reference.json](api-reference.json) sitenin kullandığı tüm okuma isteklerini, gövde örneklerini ve doğrulama durumunu listeler.
- [Kapsam haritası](KAPSAM.md) şirket ve fon ekranlarını, finansal tabloları, hak kullanımlarını ve KAP’ın abonelikli veri servisini açıklar.
- [Pilot ve doğrulamalar](PILOT.md) örnek girdileri, tarayıcı sonuçlarını, HTTP kontrollerini ve `api-anything` şirket arama tarifini içerir.

## Notlar:

- Site Next.js ile yapılmış. API yolları istemci paketindeki bir sabit tablosunda toplanıyor.
- Sayfa kaynağında kullanıcı verisi toplayan `market-data-tracker.js` adlı bir izleme betiği yükleniyor. API istekleri bu betiğe ihtiyaç duymaz.
