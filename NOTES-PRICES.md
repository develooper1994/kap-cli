# Fiyat verisi için not

KAP bir bildirim platformudur; piyasa fiyatı yayımlamaz. F/K, PD/DD, temettü verimi gibi fiyata dayalı oranlar için ayrı bir kaynak gerekir. Bu doküman ileride kurulacak hatlar için bir başlangıç listesidir; bu deponun doğrudan konusu değildir. Her kaynak için ayrı bir ETL hattı kurulması, sonuçların ortak bir anahtarla (`stock_code`, ISIN, tarih) `kapetl` veritabanına bağlanması planlanıyor.

## Fonlar: tefas-cli

Yatırım fonları, emeklilik fonları ve borsa yatırım fonları için fiyat, toplam değer, pay sayısı, yatırımcı sayısı ve portföy dağılımı **[tefas-cli](https://github.com/develooper1994/tefas-cli)** projesiyle çekilir. KAP tarafındaki fon bildirimleri (`funds`, fon `disclosures`, portföy dağılım raporu `documents`) fon kodu üzerinden tefas-cli verisine bağlanabilir.

## Diğer varlıklar için aday kaynaklar

| Varlık | Aday kaynak | Not |
| --- | --- | --- |
| BIST pay fiyatları (gün sonu) | Borsa İstanbul veri yayın ürünleri (lisanslı); Yahoo Finance (`XXXXX.IS`) | Borsa İstanbul verisinin yeniden dağıtımı lisansa bağlıdır. Ücretsiz kaynaklar genelde gecikmeli ve kişisel kullanım koşulludur. |
| Endeksler (BIST 100, BIST 30 …) | Yahoo Finance (`XU100.IS`), yatırım kuruluşlarının açık sayfaları | Endeks üyelikleri zaten `company_groups` tablosunda. |
| Döviz kurları | TCMB gösterge kurları (`tcmb.gov.tr/kurlar/today.xml`, günlük XML); TCMB EVDS | Resmî ve ücretsiz. EVDS için anahtar gerekir. |
| Faiz, enflasyon, makro seriler | TCMB EVDS, TÜİK | Enflasyon düzeltmesi (TMS 29) yorumunda gerekli. |
| Altın ve emtia | Borsa İstanbul Kıymetli Madenler Piyasası, TCMB, LBMA | Gram altın TL fiyatı kur × ons fiyatından da türetilebilir. |
| Devlet tahvili ve bonolar | Borsa İstanbul Borçlanma Araçları Piyasası, TCMB | Getiri eğrisi için. |
| Kripto varlıklar | Borsaların herkese açık API’leri | Kapsam dışı, yalnızca kayıt için. |

## Hat kurarken dikkat edilecekler

- Her kaynağın kullanım koşulları ve lisansı ayrı ayrı okunmalı; yeniden dağıtım çoğu zaman yasaktır.
- Fiyatlar düzeltilmiş (bölünme, bedelsiz, temettü) ve düzeltilmemiş olarak ayrı tutulmalı. Sermaye artırımı ve temettü olayları KAP’ın hak kullanım verisinden (`ca_events`, hak kullanımı bildirimleri) gelir; düzeltme katsayıları buradan hesaplanabilir.
- Zaman damgaları İstanbul saatine (UTC+3) göre ve işlem günü takvimiyle eşlenmeli.
- `kapetl` ile aynı ilke: tek kaynak, bir kez kaydedilen veri kaynağı (`data_sources`), su seviyesiyle kaldığı yerden devam, nazik istek aralığı.
