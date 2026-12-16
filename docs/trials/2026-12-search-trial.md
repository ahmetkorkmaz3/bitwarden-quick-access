# Arama denemesi raporu (Plan 2, Task 10)

Tarih: 2026-12-17
Araç: `qv-probe search` (release yapı, commit `33802d6` ve bu commit)
Sunucu: bitwarden.com, 1 hesap
Karar: **GEÇTİ**

## Sonuçlar

| Ölçüm | Değer | Sınır |
|---|---|---|
| Kilit açma ve dizin kurma | 104–115 ms | — |
| Dizindeki öğeler | 552 | — |
| Tek arama, sorgu `github` | 30–34 µs | 5000 µs |
| Tek arama, boş sorgu ve `https://github.com` bağlamı | 11 µs | 5000 µs |

Arama süresi 100 tekrarın ortalamasıdır.

## Öğe sayıları

```
account 1: stored 1652, trashed 1100, usable 552, skipped 0, failed orgs 0
```

Plan 1 denemesi 1652 öğe saydı. O sayı çöp kutusundaki öğeleri de içerir.
Çöp kutusundaki 1100 öğe dizine bilerek girmez. Şifresi çözülemeyen öğe yok.

## Doğruluk

- `github` sorgusu adında "GitHub" olan 5 öğeyi buldu. İki GitHub girişi ilk sıradadır.
- `https://github.com` bağlamı iki GitHub girişini ilk sıraya koydu.
  Boş sorguda bağlamla eşleşmeyen öğeler, eşleşen öğelerden sonra ada göre sıralanır.

## Test edilmeyenler

- Birden fazla hesap.
- Kısa sorgularda yazım hatası puanı (M6). Bu durum açık kalır.
