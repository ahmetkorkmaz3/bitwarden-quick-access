# Giriş denemesi raporu (Plan 1, Task 9)

Tarih: 2026-12-16
Araç: `qv-probe` (commit `d62d3c7`)
Karar: **DEVAM**

## Sonuçlar

| # | Sunucu | Komut | client_id | Sonuç |
|---|---|---|---|---|
| 1 | bitwarden.com | `login-password` | `cli` | İlk deneme: ret, `Server(400)`, "No client version header found". Düzeltmeden sonra: `login: ok` |
| 2 | bitwarden.com | `login-apikey` | `cli` | İlk deneme: aynı ret. Düzeltmeden sonra: `login: ok` |
| 3 | bitwarden.eu | — | — | Test edilemedi (EU hesabı yok) |
| 4 | Vaultwarden 1.37.5 (yerel) | `login-password`, `login-apikey` | `cli` | `login: ok` (otomatik testler) |
| 5 | SSO organizasyonu | — | — | Test edilemedi |
| 6 | Duo hesabı | — | — | Test edilemedi |
| 7 | WebAuthn hesabı | — | — | Test edilemedi |

Satır 1 ve 2, düzeltmeden sonra aynı çıktıyı verdi:

```
login: ok
kdf: pbkdf2 iterations=600000
user key: decrypted
orgs: 0
ciphers: 1652
cipher names decrypted: 1652/1652
personal: 1652/1652
org: 0/0
ciphers with item key: 1652
skipped ciphers: 0
failed orgs: 0
```

Gerçek bir kasada 1652 öğenin tamamı çözüldü. Öğelerin tamamı öğe anahtarı (`cipher.key`) kullanıyor. Bu yol da çalışıyor.

## İlk ret ve düzeltme

bitwarden.com, `Bitwarden-Client-Version` header'ı olmayan girişi reddediyor (`ClientVersionValidator.cs`, bitwarden/server `1115778c`). v2 şifreleme kullanan hesaplar için sunucu en az 2026.10.1 sürümünü istiyor. Düzeltme: her istek `Bitwarden-Client-Version: 2026.11.2` gönderiyor (resmi CLI sürümü `cli-v2026.11.2`). Bu header için Bitwarden'dan onay gerekmedi.

## Kararlar

1. Satır 1 ve 2 çalıştı. Tasarımdaki kurala göre proje devam eder.
2. Uygulama `client_id=cli` kullanır. `desktop` denenmedi, çünkü `cli` ilk denemede kabul edildi.
3. `CLIENT_VERSION` sabiti Bitwarden sunucusunun alt sınırının altına düşmemeli. Plan 5'teki günlük CI testi bu riski yakalar.
4. SSO, Duo, WebAuthn ve bitwarden.eu henüz doğrulanmadı. Bu yollar ilk sürümden önce uygun hesaplarla denenir. Kod ve kaynak araştırması hazır (`docs/trials/2026-12-duo-webauthn-research.md`).

## Açık riskler

- Bitwarden API'yi veya sürüm kuralını değiştirebilir. Plan 5'teki günlük CI testi bu değişikliği kullanıcılardan önce yakalar.
- v2 şifreleme (EncString tip 7) desteklenmiyor. Bu denemedeki hesap v2 kullanmıyor. Bitwarden v2'yi yaygınlaştırırsa bu destek Plan 2'ye girmeli.
