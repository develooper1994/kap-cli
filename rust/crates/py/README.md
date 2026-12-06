# kapetl (Python)

KAP'ın ([kap.org.tr](https://www.kap.org.tr)) herkese açık verisini tarayıcı olmadan çekip çevrimdışı bir SQLite veritabanına yazan ETL. Çekirdek Rust ile yazılmıştır; bu paket aynı motoru Python'dan kullanır ve `kapetl` komutunu da kurar.

```
pip install kapetl
```

Wheel'ler Linux (x86_64, aarch64, musl), Windows ve macOS (universal2) için, CPython 3.9 ve sonrası (abi3) içindir. Rust derleyicisi gerekmez.

## Kullanım

```python
import kapetl

db = kapetl.Database()            # varsayılan yol: KAPETL_DB ya da kullanıcı veri dizini
db.reference()                    # şirketler, fonlar, sektörler, endeksler
db.update()                       # son bildirimler, detaylar, tablolar

db.find("aselsan")                # isimle ara; numara gerekmez
db.company("ASELSAN")             # özet, sektör, endeksler, işlem durumu
fin = db.financials("ASELSAN", year="2025", period="12")
fin["heading"], fin["rows"][:5]

db.news("THY", days=3)            # son bildirimler
db.calendar(days=30)              # beklenen bildirimler
db.search("temettü")              # tam metin arama
db.latest()                       # canlı akış (ağ)

db.query("SELECT count(*) AS n FROM statement_cells")   # salt okunur SQL
```

Satırlar `dict` listesi olarak döner, bu yüzden pandas'a doğrudan verilebilir: `pandas.DataFrame(db.news())`.

Ağ çağrıları KAP'ı yormamak için istekler arasında `interval` saniye bekler (varsayılan 0,5). Site isteği engellerse `kapetl.BlockedError`, diğer hatalarda `kapetl.KapError` fırlatılır.

### Ağ olmadan

```python
kapetl.parse_statement(open("tablo.xls", "rb").read())   # KAP finansal tablo dosyası
kapetl.analyse_document(pdf_bytes, file_name="ek.pdf")    # PDF/XLSX/DOCX metni
kapetl.fold("İSTANBUL")                                   # Türkçe büyük/küçük harf katlama
kapetl.api_reference()                                    # bilinen KAP çağrıları
```

### Komut satırı

`kapetl` komutu Rust ikilisiyle aynıdır: `kapetl build`, `kapetl update`, `kapetl company ASELSAN`, `kapetl financials ASELSAN --format csv`, `kapetl serve`, `kapetl check`. `kapetl --help` hepsini listeler. Python içinden `kapetl.cli(["status"])`.

## Notlar

- Fon fiyatları ve fon verileri bu paketin konusu değildir; onlar için [tefas-cli](https://github.com/develooper1994/tefas-cli).
- Ayrıntılı belgeler, şema ve veri kaynakları: [depo](https://github.com/develooper1994/kap-cli).

Lisans: MIT.
