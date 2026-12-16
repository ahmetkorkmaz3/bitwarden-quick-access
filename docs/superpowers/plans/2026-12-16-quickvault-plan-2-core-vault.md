# QuickVault Plan 2: Çekirdek kasa (çoklu hesap, önbellek, kilit, arama, TOTP)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `quickvault-core` içinde Swift arayüzünün (Plan 3) kullanacağı kasa katmanını yazmak: öğe modeli ve gizli alanların istek üzerine çözülmesi, URI eşleştirme, TOTP, bulanık arama, şifreli disk önbelleği, hesap kilidi ve senkronizasyon, çoklu hesap yönetimi ve kilit zaman aşımı. Sonunda `qv-probe search` ile gerçek kasada arama hızı ölçülür.

**Architecture:** Mevcut `api`, `crypto`, `session` modüllerinin üstüne üç yeni modül gelir. `vault` (öğe modeli, çözme, URI eşleştirme, TOTP, arama), `store` (diskteki şifreli hesap dosyaları), `account` (tek hesabın kilit/senkronizasyon durumu ve çoklu hesap yöneticisi). Arama indeksi yalnızca gizli olmayan alanları (ad, kullanıcı adı, URI, kart markası ve son 4 hane, kimlik adı) çözülmüş tutar. Şifre, TOTP tohumu, kart numarası, güvenlik kodu, gizli alanlar ve notlar yalnızca istenince çözülür ve `Zeroizing` döner. Uygulama sunucuya hiç yazmaz.

**Tech Stack:** Rust 2021, mevcut bağımlılıklar, ek olarak `nucleo-matcher` (bulanık arama), `psl` (public suffix list, base domain), `regex` (URI regex eşleştirme), `sha2`/`sha1`/`hmac` (TOTP, zaten var), `data-encoding` veya `base32` (TOTP tohumu), `tempfile` (dev).

**Spec:** `docs/superpowers/specs/2026-12-16-bitwarden-quick-access-design.md`
**Önceki plan:** `docs/superpowers/plans/2026-12-16-quickvault-plan-1-login-trial.md` (tamamlandı, deneme sonucu `docs/trials/2026-12-login-trial.md`)

## Plan dizisindeki yeri

| Plan | İçerik | Durum |
|---|---|---|
| 1 | Şifreleme, giriş, senkronizasyon, `qv-probe`, deneme | Bitti (DEVAM) |
| **2 (bu plan)** | Öğe modeli, URI eşleştirme, TOTP, arama, şifreli önbellek, hesap kilidi, çoklu hesap, politikalar, öğe bayrakları | Şimdi |
| 3 | `uniffi` köprüsü ve Swift uygulaması | Plan 2 sonrası |
| 4 | Bağlam ve doldurma | Plan 3 sonrası |
| 5 | Dağıtım ve CI | Plan 4 sonrası |

## Global Constraints

- Uygulama Bitwarden'dan hiçbir onay gerektirmez. Yalnızca `client_id=cli` (deneme kararı) ve resmi API uçları. Her istek `Bitwarden-Client-Version` gönderir. `Bitwarden-Client-Name` asla gönderilmez.
- Uygulama kasayı yalnızca okur. Öğe oluşturan, değiştiren veya silen hiçbir istek yok.
- Çözülmüş veri diske yazılmaz. Diske yazılan her şey ya sunucunun gönderdiği şifreli halidir ya da kullanıcı anahtarı ile şifrelenmiştir. Tek istisna hesap başlığı: sunucu adresi, e-posta, KDF ayarı ve korumalı (şifreli) kullanıcı anahtarı.
- Dosyalar `0600`, klasörler `0700` izinli. Yazma atomik (geçici dosya + `rename`).
- Anahtar ve şifre tutan tipler `Zeroize`/`ZeroizeOnDrop` uygular. `Debug` çıktısı değeri göstermez. Hata mesajları gizli değer veya öğe içeriği taşımaz.
- Gizli alanlar (şifre, TOTP tohumu ve kodu, kart numarası, güvenlik kodu, gizli özel alanlar, notlar, SSH özel anahtarı, kimlik numaraları) arama indeksinde tutulmaz. İstenince çözülür.
- Kilitlenince hesabın bellekteki tüm çözülmüş verisi ve anahtarları silinir.
- Bozuk tek bir öğe, alan veya organizasyon tüm kasayı kilitlemez (Plan 1 kuralı R15 devam eder).
- Varsayılan kilit zaman aşımı 15 dakika. Organizasyon politikası "en fazla kasa zaman aşımı" bu değeri düşürür.
- Arama: 10.000 öğede bir tuş vuruşu 5 ms altında (release derleme).
- Çekirdek kütüphane platform yolu bilmez: kök klasör dışarıdan verilir.
- Bitwarden'a özel sayısal değerler (öğe tipleri, alan tipleri, URI eşleştirme tipleri, politika tipleri) kaynak kodundan alınır ve yorumda dosya yolu ve commit ile belirtilir. Uydurulmaz. Referans: `bitwarden/server` commit `1115778cd68190375a909d700483ba70c0d7e9bd`, `bitwarden/clients` güncel `main`.
- Her commit mesajı `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` ile biter.
- Lisans GPL-3.0. Ürün adında "Bitwarden" yok.

## Review Focus

1. **Kilitli hesapta arama veya çözme:** kullanıcı kilitli hesabın öğesini istemeye çalışır. Beklenen: `Error::Locked`, panik veya eski verinin dönmesi yok. Test: Task 8, `locked_account_refuses_search_and_reveal`.
2. **Uygulama kapanırken veya yazma sırasında kesilme:** önbellek dosyası yarım kalırsa sonraki açılışta hesap kaybolmamalı. Beklenen: eski dosya geçerli kalır. Test: Task 7, `interrupted_write_keeps_previous_file`.
3. **Ana şifre sunucuda değişti:** önbellekteki korumalı anahtar eskidir, çevrimdışı kilit açma yeni şifreyle başarısız olur. Beklenen: `InvalidCredentials` ve senkronizasyonda yeni başlık yazılır. Test: Task 8, `password_change_on_server_updates_header`.
4. **Erişim token'ının süresi doldu:** senkronizasyon 401 alır. Beklenen: bir kez yenile ve tekrar dene. yenileme de başarısızsa `SessionExpired`, kasa kilitlenmez. Test: Task 8, `expired_access_token_refreshes_once`.
5. **Aynı e-posta iki kez eklenir veya aynı hesap iki sunucuda:** Beklenen: aynı sunucu + aynı kullanıcı kimliği ikinci kez eklenmez (`AccountExists`), farklı sunucudaki aynı e-posta ayrı hesaptır. Test: Task 9, `duplicate_account_is_rejected`.

---

## Dosya yapısı

```
crates/quickvault-core/src/
  error.rs                    (değişir) yeni varyantlar
  api/client.rs               (değişir) net_err, url_err buraya taşınır
  api/environment.rs          (değişir) https zorunlu (loopback hariç), userinfo yasak
  api/sync.rs                 (değişir) CipherRaw: notes, favorite, folder_id; revision_date isteği
  vault/mod.rs
  vault/model.rs              CipherKind, ItemSummary, FieldRef, RevealPurpose, ItemId
  vault/decrypt.rs            CipherRaw -> ItemSummary, reveal()
  vault/uri_match.rs          UriMatch, Bitwarden eşleştirme kuralları
  vault/totp.rs               TotpSpec, kod üretimi
  vault/search.rs             SearchIndex, Context, SearchHit, kullanım sıralaması
  store/mod.rs
  store/files.rs              atomik yazma, izinler
  store/account_store.rs      AccountHeader, SealedState, vault blob
  account/mod.rs
  account/account.rs          Account (Locked/Unlocked), unlock, lock, sync, reveal
  account/manager.rs          AccountManager, birleşik arama, zaman aşımı
  account/policy.rs           politika okuma (en fazla zaman aşımı)
crates/qv-probe/src/main.rs   (değişir) `search` komutu
```

---

### Task 1: Plan 1 temizliği ve hata tipleri

Plan 1'in ertelenen maddeleri. Sonraki task'lar bu tiplere dayanır.

**Files:**
- Modify: `src/error.rs`, `src/api/client.rs`, `src/api/identity.rs`, `src/api/sync.rs`, `src/api/environment.rs`, `src/crypto/kdf.rs`, `src/crypto/sym_key.rs`, `src/crypto/enc_string.rs`, `crates/quickvault-core/Cargo.toml`, `crates/qv-probe/src/main.rs` (hata satırları), `tests/common/mod.rs`

**Interfaces:**
- Produces (yeni `Error` varyantları, hepsi sabit metin veya sayı taşır):
  - `Protocol(&'static str)` — sunucu yanıtı beklenen biçimde değil. Şu an `Crypto("invalid sync response")`, `Crypto("invalid prelogin response")` ve benzeri ayrıştırma hataları buna geçer.
  - `Locked` — hesap kilitli.
  - `SessionExpired` — yenileme token'ı da geçersiz, yeniden giriş gerekir.
  - `UnknownAccount`, `UnknownItem`, `AccountExists`
  - `RepromptRequired` — öğe ana şifreyi tekrar ister.
  - `PasswordHidden` — "şifreyi gizle" yetkili organizasyon öğesi, yalnızca doldurulabilir.
  - `InsecureServerUrl` — `http://` (loopback değil) veya URL içinde kullanıcı bilgisi.
  - `Storage(&'static str)` — disk okuma/yazma hatası. Yol veya içerik taşımaz.
- `net_err`, `url_err` `api/client.rs` içine taşınır (`pub(crate)`).
- `MasterKey::password_hash(&self, password: &str) -> Zeroizing<String>`
- `SecondFactor` içindeki token ve OTP alanları `Zeroizing<String>`.
- `Environment::from_region(r: &Region) -> Result<Environment>` — `SelfHosted(url)`: şema `https` değilse ve host loopback (`localhost`, `127.0.0.0/8`, `::1`) değilse `InsecureServerUrl`. URL'de kullanıcı adı veya şifre varsa `InsecureServerUrl`. (İmza değişir. Tüm çağıranlar güncellenir.)
- `aes` ve `cbc` crate'lerinde `zeroize` özelliği açılır. `SymmetricKey::from_bytes` yığında sıfırlanmayan kopya bırakmaz.
- 2FA yanıtında sağlayıcı listesi boşsa `map_error` `Protocol("empty two-factor provider list")` döner.

- [ ] **Step 1: Başarısız testleri yaz**

```rust
#[test] fn self_hosted_http_non_loopback_is_rejected() {
    assert!(matches!(Environment::from_region(&Region::SelfHosted("http://vault.example.com".parse().unwrap())), Err(Error::InsecureServerUrl)));
}
#[test] fn self_hosted_http_loopback_is_allowed() {
    for u in ["http://127.0.0.1:8099", "http://localhost:8080", "http://[::1]:8000"] {
        assert!(Environment::from_region(&Region::SelfHosted(u.parse().unwrap())).is_ok(), "{u}");
    }
}
#[test] fn userinfo_in_url_is_rejected() {
    assert!(matches!(Environment::from_region(&Region::SelfHosted("https://u:p@vault.example.com".parse().unwrap())), Err(Error::InsecureServerUrl)));
}
#[test] fn malformed_sync_is_protocol_error() {
    assert!(matches!(SyncResponse::from_json("{}"), Err(Error::Protocol(_))));
}
#[test] fn empty_two_factor_list_is_protocol_error() {
    let body = r#"{"error":"invalid_grant","TwoFactorProviders2":{}}"#;
    assert!(matches!(map_error(400, body, Some(Grant::Password)), Error::Protocol(_)));
}
#[tokio::test] async fn refresh_with_invalid_token_is_server_error_with_message() { /* yerel dinleyici: 400 invalid_grant -> Server{400, mesaj} */ }
```

Ayrıca: `password_hash` dönüş tipinin `Zeroizing<String>` olduğunu derleme zamanında kanıtlayan bir test (`let h: Zeroizing<String> = mk.password_hash("x");`).

- [ ] **Step 2: Testlerin başarısız olduğunu gör**

Run: `cargo test -p quickvault-core --release`
Expected: derleme hatası veya yeni testler FAIL.

- [ ] **Step 3: Değişiklikleri yap**

`qv-probe` hata satırı eşlemesine yeni varyantları ekle (`error: Protocol(<metin>)`, `error: InsecureServerUrl` vb.). `--server http://...` (loopback değil) uyarısı artık hata olur: `error: InsecureServerUrl`, çıkış kodu 1. Bu davranışı test eden mevcut CLI testini güncelle. Test yardımcılarında ortak şifreleme yardımcılarını birleştir. Test geçici klasörlerini `tempfile::TempDir` ile değiştir (sızıntı yok).

- [ ] **Step 4: Tüm testlerin geçtiğini gör**

Run: `QV_VAULTWARDEN_URL=http://127.0.0.1:8099 cargo test --workspace --release` ve `cargo clippy --workspace --all-targets -- -D warnings`
Expected: tümü PASS, uyarı yok.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "refactor(core): add protocol/state errors, https-only servers, zeroized hashes

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Şifreli öğe alanlarının tipli modeli

**Files:**
- Modify: `src/api/sync.rs` (`CipherRaw` alanları)
- Create: `src/vault/mod.rs`, `src/vault/model.rs`
- Test: `src/vault/model.rs` içinde `mod tests`

**Interfaces:**
- Consumes: `CipherRaw`, `EncString`
- Produces:
  - `CipherRaw` ek alanları: `notes: Option<EncString>`, `favorite: bool`, `folder_id: Option<Uuid>`. Bozuk EncString alanı `None` olur (öğenin tamamı düşmez). Adı (`name`) bozuk öğe Plan 1'deki gibi atlanır.
  - `pub enum CipherKind { Login(LoginEnc), SecureNote, Card(CardEnc), Identity(IdentityEnc), SshKey(SshKeyEnc) }` — hepsi hâlâ şifreli (`Option<EncString>` alanlar).
  - `pub struct LoginEnc { username, password, totp: Option<EncString>, uris: Vec<UriEnc> }`
  - `pub struct UriEnc { uri: Option<EncString>, match_type: Option<UriMatchType> }`
  - `pub enum UriMatchType { Domain, Host, StartsWith, Exact, RegularExpression, Never }` — sayısal değerler Bitwarden kaynağından (`UriMatchType` enum'u), yorumda kaynak.
  - `pub struct CardEnc { cardholder_name, brand, number, exp_month, exp_year, code }`
  - `pub struct IdentityEnc { title, first_name, middle_name, last_name, address1, address2, address3, city, state, postal_code, country, company, email, phone, ssn, username, passport_number, license_number }`
  - `pub struct SshKeyEnc { private_key, public_key, fingerprint }`
  - `pub struct FieldEnc { name: Option<EncString>, value: Option<EncString>, kind: FieldKind, linked_id: Option<u32> }`
  - `pub enum FieldKind { Text, Hidden, Boolean, Linked }` — sayısal değerler kaynaktan.
  - `pub fn parse_kind(raw: &CipherRaw) -> Result<CipherKind>` — öğe tipi sayıları kaynaktan (Login, SecureNote, Card, Identity, SshKey). Bilinmeyen tip `Protocol("unknown cipher type")`.
  - `pub fn parse_fields(raw: &CipherRaw) -> Vec<FieldEnc>` — bozuk alan girdisi atlanır.

- [ ] **Step 1: Başarısız testleri yaz**

Gerçek sync JSON biçiminde (camelCase ve PascalCase) her öğe tipi için bir örnek. Değerler `EncString::encrypt` ile üretilir. Testler:
`login_with_uris_and_match_types_parses`, `card_parses`, `identity_parses`, `secure_note_parses`, `ssh_key_parses`, `custom_fields_with_all_kinds_parse`, `bad_field_value_becomes_none_not_error`, `unknown_cipher_type_is_protocol_error`, `notes_favorite_folder_parse`.

- [ ] **Step 2: Testlerin başarısız olduğunu gör** — Run: `cargo test -p quickvault-core --release vault::model`

- [ ] **Step 3: Tipleri ve ayrıştırmayı yaz** — Kaynak sayıları `bitwarden/server` içindeki `CipherType`, `FieldType`, `UriMatchType` enum'larından al. Dosya yolu ve commit'i yorumda yaz.

- [ ] **Step 4: Testlerin geçtiğini gör**

- [ ] **Step 5: Commit** — `feat(core): add typed encrypted cipher model`

---

### Task 3: Öğe özeti, istek üzerine çözme ve öğe bayrakları

**Files:**
- Create: `src/vault/decrypt.rs`
- Modify: `src/vault/model.rs`

**Interfaces:**
- Consumes: `CipherRaw`, `CipherKind`, `KeyChain::key_for`, `SymmetricKey`
- Produces:
  - `pub struct ItemId { pub account: Uuid, pub cipher: Uuid }` (`Copy`, `Eq`, `Hash`)
  - `pub struct ItemSummary` — yalnızca gizli olmayan, çözülmüş alanlar: `id: ItemId`, `org_id: Option<Uuid>`, `kind: SummaryKind`, `name: String`, `subtitle: Option<String>`, `uris: Vec<String>`, `favorite: bool`, `reprompt: bool`, `view_password: bool`, `has_totp: bool`, `has_password: bool`, `field_names: Vec<(usize, String, FieldKind)>`.
    - `SummaryKind`: `Login`, `SecureNote`, `Card`, `Identity`, `SshKey`.
    - `subtitle`: Login için kullanıcı adı. Card için `"<marka> •••• <son 4>"`. Identity için ad soyad. SshKey için parmak izi. SecureNote için `None`.
    - Kart numarası özete yalnızca son 4 hane olarak girer. Tam numara özette tutulmaz.
  - `pub fn summarize(raw: &CipherRaw, keys: &KeyChain, account: Uuid) -> Result<ItemSummary>` — ad çözülemezse hata. Diğer alan çözülemezse o alan boş kalır.
  - `pub enum FieldRef { Username, Password, Totp, Notes, CardNumber, CardCode, CardExpiry, IdentityField(IdentityFieldName), SshPrivateKey, SshPublicKey, Custom(usize), Uri(usize) }`
  - `pub enum RevealPurpose { Display, Copy, Fill }`
  - `pub struct RepromptGrant { .. }` — alanı gizli, yalnızca `Account` (Task 8) üretir. Bu task'ta `pub(crate) fn new_for_tests()` yeterli.
  - `pub fn reveal(raw: &CipherRaw, keys: &KeyChain, field: FieldRef, purpose: RevealPurpose, grant: Option<&RepromptGrant>) -> Result<Zeroizing<String>>`
    - Gizli alan (Password, Totp tohumu, Notes, CardNumber, CardCode, SshPrivateKey, Hidden tipli Custom, kimlikte ssn/passport/license) ve öğe `reprompt` ise `grant` yoksa `RepromptRequired`.
    - Öğe `view_password == false` ise Password ve Hidden Custom için `Display` ve `Copy` → `PasswordHidden`, `Fill` izinli.
    - `Totp` alanı tohumu döner (kodu Task 5 üretir).
    - Alan yoksa `UnknownItem` değil `Protocol("field not present")`.

- [ ] **Step 1: Başarısız testleri yaz**

`summary_has_no_secret_fields` (özetin `Debug` ve tüm alanlarında şifre, tam kart numarası, kod, not metni geçmez), `card_summary_shows_brand_and_last_four`, `bad_username_keeps_item_with_empty_subtitle`, `reveal_password_for_copy`, `reprompt_item_needs_grant`, `reprompt_non_secret_field_needs_no_grant` (kullanıcı adı), `hidden_password_cannot_display_or_copy_but_can_fill`, `hidden_custom_field_follows_view_password`, `org_item_uses_org_key`, `item_key_is_used`.

- [ ] **Step 2: Başarısız olduğunu gör** — `cargo test -p quickvault-core --release vault::decrypt`
- [ ] **Step 3: Yaz**
- [ ] **Step 4: Geçtiğini gör**
- [ ] **Step 5: Commit** — `feat(core): add item summaries and on-demand field reveal`

---

### Task 4: URI eşleştirme

**Files:**
- Create: `src/vault/uri_match.rs`

**Interfaces:**
- Produces:
  - `pub fn uri_matches(item_uri: &str, match_type: Option<UriMatchType>, default: UriMatchType, page: &Url) -> bool`
    - `Domain`: iki tarafın base domain'i (public suffix list ile, `psl` crate) eşit. `http`/`https` dışı şemalar (`androidapp://`, `iosapp://`) web sayfası ile eşleşmez.
    - `Host`: host ve port eşit (port yoksa şemanın varsayılanı).
    - `StartsWith`: sayfa URL'si öğe URI'si ile başlar.
    - `Exact`: tam eşit.
    - `RegularExpression`: `regex` crate, büyük/küçük harf duyarsız. Geçersiz regex eşleşmez (panik yok). Regex boyut sınırı (`RegexBuilder::size_limit`, örnek 1 MiB) konur.
    - `Never`: hiçbir zaman.
    - Şeması olmayan öğe URI'si (`github.com`) `https://` öneki ile yorumlanır.
  - `pub fn base_domain(host: &str) -> Option<String>` — IP adresi ise host'un kendisi.
  - Bitwarden'ın "eşdeğer alan adları" (equivalent domains) özelliği bu planda yok. Kod yorumunda belirt.

- [ ] **Step 1: Başarısız testleri yaz**

Tablo testi (her satır: öğe URI, tip, sayfa, beklenen):
`https://github.com/login` Domain `https://gist.github.com/x` → true;
`https://example.co.uk` Domain `https://login.example.co.uk` → true;
`https://example.co.uk` Domain `https://other.co.uk` → false;
`https://a.example.com:8443` Host `https://a.example.com/` → false;
`https://a.example.com:443` Host `https://a.example.com/` → true;
`https://site.com/app` StartsWith `https://site.com/app/x` → true;
`https://site.com/app` Exact `https://site.com/app/` → false;
`^https://.*\.corp\.com/` RegularExpression `https://x.corp.com/` → true;
`(` RegularExpression `https://x.com` → false;
`github.com` Domain `https://github.com` → true;
`androidapp://com.x` Domain `https://x.com` → false;
`https://192.168.1.10:8000` Domain `https://192.168.1.10:9000` → true;
`https://github.com` Never `https://github.com` → false.

- [ ] **Step 2-4:** başarısız gör, yaz, geçtiğini gör — `cargo test -p quickvault-core --release vault::uri_match`
- [ ] **Step 5: Commit** — `feat(core): add Bitwarden URI matching`

---

### Task 5: TOTP

**Files:**
- Create: `src/vault/totp.rs`

**Interfaces:**
- Produces:
  - `pub struct TotpSpec { secret: Zeroizing<Vec<u8>>, algorithm: TotpAlgorithm, digits: u32, period: u64, steam: bool }` (gizli `Debug`)
  - `pub enum TotpAlgorithm { Sha1, Sha256, Sha512 }`
  - `pub fn parse_totp(seed: &str) -> Result<TotpSpec>` — üç biçim: `otpauth://totp/...?secret=..&algorithm=..&digits=..&period=..`. `steam://<base32>`. düz base32 (boşluk ve küçük harf kabul, padding isteğe bağlı). Varsayılan SHA1, 6 hane, 30 sn. `digits` 1-10, `period` 1-300 dışı → `Protocol("invalid totp parameters")`.
  - `pub fn totp_code(spec: &TotpSpec, unix_time: u64) -> Zeroizing<String>` — RFC 6238. Steam: 5 karakter, alfabe `23456789BCDFGHJKMNPQRTVWXY`.
  - `pub fn seconds_remaining(spec: &TotpSpec, unix_time: u64) -> u64`

- [ ] **Step 1: Başarısız testleri yaz**

RFC 6238 Ek B test vektörleri (SHA1, SHA256, SHA512. 8 hane. zaman 59, 1111111109, 1111111111, 1234567890, 2000000000, 20000000000). Vektörleri RFC metninden birebir kopyala ve RFC numarasını yorumda yaz. Ek testler: `otpauth_uri_parses_parameters`, `plain_base32_with_spaces_and_lowercase_parses`, `steam_code_has_five_chars_from_steam_alphabet`, `invalid_digits_rejected`, `seconds_remaining_counts_down`, `debug_hides_secret`.

- [ ] **Step 2-4:** `cargo test -p quickvault-core --release vault::totp`
- [ ] **Step 5: Commit** — `feat(core): add TOTP code generation`

---

### Task 6: Arama indeksi

**Files:**
- Create: `src/vault/search.rs`

**Interfaces:**
- Consumes: `ItemSummary`, `ItemId`, `uri_matches`
- Produces:
  - `pub struct Context { pub url: Option<Url>, pub app_bundle_id: Option<String>, pub app_name: Option<String> }`
  - `pub struct SearchHit { pub id: ItemId, pub score: u32, pub context_match: bool }`
  - `pub struct UsageStats` — `HashMap<ItemId, Usage { count: u32, last_used_unix: u64 }>`. `pub fn record(&mut self, id: ItemId, now: u64)`. `serde` ile seri hale getirilir (Task 7 şifreli saklar).
  - `pub struct SearchIndex` — `pub fn build(items: Vec<ItemSummary>) -> SearchIndex`. `pub fn replace_account(&mut self, account: Uuid, items: Vec<ItemSummary>)`. `pub fn remove_account(&mut self, account: Uuid)`. `pub fn get(&self, id: ItemId) -> Option<&ItemSummary>`. `pub fn len(&self) -> usize`.
  - `pub fn search(&self, query: &str, ctx: Option<&Context>, usage: &UsageStats, now: u64, limit: usize) -> Vec<SearchHit>`
    - Boş sorgu: bağlam eşleşen öğeler (en üstte, `context_match = true`), sonra favoriler, sonra en son kullanılanlar.
    - Dolu sorgu: `nucleo-matcher` ile ad, alt başlık ve URI host'ları üzerinde bulanık eşleşme. Puan: eşleşme puanı + bağlam bonusu + kullanım bonusu (sıklık ve yakınlık). Formül uygulayıcıya bırakılır, ama testler sırayı sabitler.
    - Bağlam eşleşmesi: `ctx.url` varsa öğe URI'leri `uri_matches` ile (varsayılan `Domain`). `url` yoksa `app_name` öğe adında kelime olarak geçiyorsa.
    - Türkçe ve aksanlı karakterler: büyük/küçük harf ve aksan duyarsız (`İ`/`i`, `ş`/`s`).

- [ ] **Step 1: Başarısız testleri yaz**

`exact_name_beats_fuzzy`, `typo_still_matches` (`gihtub` → GitHub), `context_url_items_first_on_empty_query`, `context_bonus_on_query`, `recent_usage_breaks_ties`, `favorites_after_context_on_empty_query`, `turkish_case_and_accents_match` (`istanbul` → "İSTANBUL Kart", `sifre` → "Şifre Yöneticisi"), `replace_account_keeps_other_accounts`, `limit_is_respected`.

Performans testi (`#[ignore]`, release'de çalıştırılır): 10.000 sentetik özet, 100 farklı sorgu, ortalama süre 5 ms altında.

- [ ] **Step 2-4:** `cargo test -p quickvault-core --release vault::search` ve `cargo test -p quickvault-core --release vault::search -- --ignored`
- [ ] **Step 5: Commit** — `feat(core): add fuzzy search index with context and usage ranking`

---

### Task 7: Şifreli hesap deposu

**Files:**
- Create: `src/store/mod.rs`, `src/store/files.rs`, `src/store/account_store.rs`

**Interfaces:**
- Consumes: `SymmetricKey`, `EncString`, `Kdf`, `Region`
- Produces:
  - `pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()>` — aynı klasörde geçici dosya (`0600`), `fsync`, `rename`, klasör `fsync`. Hata `Storage(..)`.
  - `pub struct AccountStore { root: PathBuf }` — `pub fn open(root: PathBuf) -> Result<AccountStore>` (kök `0700` oluşturulur, var olanın izni sıkılaştırılır).
  - `pub struct AccountHeader { pub account_id: Uuid, pub user_id: Uuid, pub region: Region, pub email: String, pub kdf: Kdf, pub protected_user_key: EncString, pub client_id: ClientId, pub device_id: Uuid, pub last_sync_revision: Option<i64> }` — açık metin JSON, `Debug` e-postayı gizler.
  - `pub struct SealedState { pub refresh_token: Zeroizing<String>, pub usage: UsageStats }` — diskte kullanıcı anahtarı ile şifreli (`EncString` tip 2).
  - Dosyalar: `<root>/accounts/<account_id>/header.json`, `state.bin` (SealedState, şifreli), `vault.bin` (son sync JSON'u, kullanıcı anahtarı ile şifreli. sunucudan gelen şifreli alanlar zaten şifreli ama e-posta, org adları gibi açık alanlar da korunur).
  - `pub fn list(&self) -> Result<Vec<AccountHeader>>` — bozuk başlık atlanır.
  - `pub fn save_header(&self, h: &AccountHeader) -> Result<()>`
  - `pub fn save_state(&self, id: Uuid, s: &SealedState, key: &SymmetricKey) -> Result<()>`, `pub fn load_state(&self, id: Uuid, key: &SymmetricKey) -> Result<SealedState>`
  - `pub fn save_vault(&self, id: Uuid, sync_json: &str, key: &SymmetricKey) -> Result<()>`, `pub fn load_vault(&self, id: Uuid, key: &SymmetricKey) -> Result<Zeroizing<String>>`
  - `pub fn remove(&self, id: Uuid) -> Result<()>` — hesap klasörünü siler.

- [ ] **Step 1: Başarısız testleri yaz** (`tempfile::TempDir`)

`header_roundtrip`, `state_and_vault_roundtrip_with_key`, `wrong_key_fails_with_mac_mismatch`, `files_are_0600_and_dirs_0700`, `existing_loose_permissions_are_tightened`, `interrupted_write_keeps_previous_file` (eski dosya + yarım geçici dosya: `load` eskiyi okur, geçici dosya bir sonraki yazmada temizlenir), `vault_file_contains_no_plaintext_email` (dosya baytlarında e-posta geçmez), `corrupt_header_is_skipped_in_list`, `remove_deletes_account_folder`.

- [ ] **Step 2-4:** `cargo test -p quickvault-core --release store::`
- [ ] **Step 5: Commit** — `feat(core): add encrypted per-account store`

---

### Task 8: Hesap: kilit, kilit açma, senkronizasyon, politika

**Files:**
- Create: `src/account/mod.rs`, `src/account/account.rs`, `src/account/policy.rs`
- Modify: `src/api/sync.rs` (`revision_date` isteği), `tests/vaultwarden_login.rs` veya yeni `tests/vaultwarden_account.rs`

**Interfaces:**
- Consumes: Task 1-7, `ApiClient`, `KeyChain`, `SyncResponse`
- Produces:
  - `impl ApiClient { pub async fn revision_date(&self, access_token: &str) -> Result<i64> }` — `GET {api}accounts/revision-date`, milisaniye.
  - `pub struct Account` — durum: `Locked` (yalnızca başlık) veya `Unlocked` (KeyChain, son sync, özetler, SealedState, erişim token'ı bellekte).
    - `pub fn header(&self) -> &AccountHeader`, `pub fn is_unlocked(&self) -> bool`
    - `pub async fn create_from_login(store: &AccountStore, client: &ApiClient, region: Region, device: &DeviceIdentity, email: &str, kdf: Kdf, master_key: &MasterKey, token: TokenResponse) -> Result<Account>` — sync yapar, kullanıcı kimliğini profilden alır, başlığı ve şifreli dosyaları yazar, açık durumda döner.
    - `pub async fn unlock_with_password(&mut self, store: &AccountStore, password: Zeroizing<String>) -> Result<()>` — çevrimdışı: başlıktaki KDF ve korumalı anahtar. Yanlış şifre `InvalidCredentials`.
    - `pub fn unlock_with_user_key(&mut self, store: &AccountStore, key: SymmetricKey) -> Result<()>` — Touch ID yolu (Plan 3). Anahtar yanlışsa `InvalidCredentials` (önbellek MAC hatasından anlaşılır).
    - `pub fn export_user_key(&self) -> Result<Zeroizing<Vec<u8>>>` — Plan 3 Secure Enclave ile sarar. Kilitliyse `Locked`.
    - `pub fn lock(&mut self)` — tüm çözülmüş veri, KeyChain, token'lar düşürülür (sıfırlanarak).
    - `pub async fn sync(&mut self, store: &AccountStore, client: &ApiClient) -> Result<SyncOutcome>` — `SyncOutcome { changed: bool, items: usize, skipped: usize, failed_orgs: usize }`. Önce `revision_date`. değişmediyse `changed: false`. 401 → bir kez `refresh`, sonra tekrar. yenileme de başarısızsa `SessionExpired` (kasa açık kalır). Profildeki korumalı kullanıcı anahtarı başlıktakinden farklıysa (şifre değişti) başlık güncellenir.
    - `pub fn summaries(&self) -> Result<&[ItemSummary]>` — kilitliyse `Locked`.
    - `pub fn reveal(&self, item: ItemId, field: FieldRef, purpose: RevealPurpose, grant: Option<&RepromptGrant>) -> Result<Zeroizing<String>>`
    - `pub fn totp(&self, item: ItemId, grant: Option<&RepromptGrant>, unix_time: u64) -> Result<(Zeroizing<String>, u64)>` — kod ve kalan saniye.
    - `pub async fn verify_master_password(&self, password: Zeroizing<String>) -> Result<RepromptGrant>`, `pub fn verify_user_key(&self, key: &SymmetricKey) -> Result<RepromptGrant>`
    - `pub fn record_use(&mut self, store: &AccountStore, item: ItemId, now: u64) -> Result<()>` — kullanım bilgisini şifreli state'e yazar.
    - `pub fn policy_max_timeout(&self) -> Option<Duration>`
  - `policy.rs`: `pub fn max_vault_timeout(policies: &[PolicyRaw]) -> Option<Duration>` — yalnızca etkin, "MaximumVaultTimeout" tipli politikalar (tip sayısı ve `data` biçimi Bitwarden kaynağından). Birden fazlaysa en küçüğü.

- [ ] **Step 1: Başarısız testleri yaz**

Birim testleri (sunucusuz, yerel dinleyici veya sahte sync JSON):
`locked_account_refuses_search_and_reveal`, `unlock_with_wrong_password_is_invalid_credentials`, `lock_drops_keys_and_summaries`, `unlock_with_user_key_roundtrip_via_export`, `expired_access_token_refreshes_once`, `refresh_failure_is_session_expired_and_vault_stays_open`, `unchanged_revision_skips_full_sync`, `max_vault_timeout_policy_parsed`, `disabled_policy_ignored`, `smallest_of_multiple_policies_wins`, `verify_master_password_grants_reprompt`.

Entegrasyon testleri (Vaultwarden):
`create_unlock_lock_cycle_offline` (oluştur, kilitle, ağ yokken şifre ile aç, özetler aynı), `sync_picks_up_new_item`, `password_change_on_server_updates_header` (Vaultwarden'da şifre değiştir: test yardımcısı `POST /api/accounts/password`. eski şifre ile çevrimdışı açılır, sync sonrası başlık yeni anahtarı taşır ve yeni şifre ile açılır).

- [ ] **Step 2-4:** `cargo test -p quickvault-core --release account::` ve Vaultwarden ile tam paket
- [ ] **Step 5: Commit** — `feat(core): add account lock, unlock, sync and policies`

---

### Task 9: Hesap yöneticisi ve kilit zaman aşımı

**Files:**
- Create: `src/account/manager.rs`

**Interfaces:**
- Consumes: `Account`, `AccountStore`, `SearchIndex`, `UsageStats`
- Produces:
  - `pub trait Clock { fn now_unix(&self) -> u64. }` ve `pub struct SystemClock`
  - `pub struct AccountManager` — `pub fn load(store: AccountStore, clock: Box<dyn Clock + Send + Sync>) -> Result<AccountManager>` (tüm hesaplar kilitli yüklenir).
    - `pub fn accounts(&self) -> Vec<AccountInfo>` — `AccountInfo { id, email, region, unlocked: bool }` (`Debug` e-postayı gizler).
    - `pub async fn add(&mut self, account: Account) -> Result<Uuid>` — aynı `region` + `user_id` varsa `AccountExists`.
    - `pub fn remove(&mut self, id: Uuid) -> Result<()>` — kilitler, indeksten ve diskten siler.
    - `pub fn account_mut(&mut self, id: Uuid) -> Result<&mut Account>`
    - `pub fn refresh_index(&mut self, id: Uuid) -> Result<()>` — hesap açılınca veya sync sonrası.
    - `pub fn search(&self, query: &str, ctx: Option<&Context>, limit: usize) -> Vec<SearchHit>` — yalnızca açık hesaplar.
    - `pub fn lock(&mut self, id: Uuid)`, `pub fn lock_all(&mut self)` — uyku, ekran kilidi, kullanıcı değiştirme (Plan 3 çağırır).
    - `pub fn set_timeout(&mut self, minutes: u32)` — kullanıcı ayarı, varsayılan 15.
    - `pub fn touch(&mut self)` — kullanıcı etkinliği.
    - `pub fn tick(&mut self) -> Vec<Uuid>` — süresi dolan hesapları kilitler, kilitlenenleri döner. Etkin süre: `min(kullanıcı ayarı, hesabın politika sınırı)`, her hesap için ayrı.

- [ ] **Step 1: Başarısız testleri yaz** (sahte saat)

`all_accounts_load_locked`, `duplicate_account_is_rejected`, `same_email_on_other_region_is_separate_account`, `search_merges_unlocked_accounts_only`, `tick_locks_after_timeout`, `touch_resets_idle_timer`, `policy_timeout_shorter_than_setting_wins_per_account`, `lock_all_clears_index`, `remove_deletes_from_disk_and_index`.

- [ ] **Step 2-4:** `cargo test -p quickvault-core --release account::manager`
- [ ] **Step 5: Commit** — `feat(core): add multi-account manager with idle lock`

---

### Task 10: `qv-probe search` ve gerçek kasada ölçüm

**Files:**
- Modify: `crates/qv-probe/src/main.rs`, `crates/qv-probe/tests/cli.rs`

**Interfaces:**
- Consumes: `AccountManager`, `Account`, `AccountStore`
- Produces: yeni komutlar.
  - `qv-probe --server .. login-password --email .. --save` — mevcut girişten sonra hesabı `--store <klasör>` (varsayılan `~/Library/Application Support/QuickVault/probe-store`) içine kaydeder.
  - `qv-probe --store <klasör> search <sorgu> [--url <url>]` — kayıtlı hesapları listeler, ana şifreyi sorar (gizli giriş), kilidi çevrimdışı açar, arar. Çıktı: her sonuç için `<ad>  |  <alt başlık>  |  <ilk URI host'u>`, en fazla 10 satır, sonra `unlock ms: <n>`, `index items: <n>`, `search us: <n>` (mikro saniye, 100 tekrarın ortalaması). Şifre, TOTP, not, kart numarası veya kod asla yazılmaz.
  - Sorgu ve sonuçlar kullanıcının kendi terminaline yazılır. Bu, Plan 1'deki "öğe adı yazılmaz" kuralının bilinçli bir istisnasıdır: arama sonucunu görmek bu komutun amacıdır.

- [ ] **Step 1: Başarısız CLI testini yaz** (Vaultwarden): kayıt + giriş `--save`, sonra `search github` → çıktıda öğe adı ve `search us:` var, şifre metni yok.
- [ ] **Step 2-4:** başarısız gör, yaz, geçtiğini gör. Tam paketi bir kez çalıştır.
- [ ] **Step 5: Commit** — `feat(probe): add saved accounts and offline search`
- [ ] **Step 6: Kullanıcıyla gerçek kasa ölçümü** — Kullanıcı bitwarden.com hesabıyla `--save` ve `search` çalıştırır. `search us` 5000 altında olmalı (5 ms hedefi). Sonuç `docs/trials/2026-12-search-trial.md` dosyasına yazılır (yalnızca sayılar).

---

## Self-review notları (plan yazarının)

- Spec kapsamı, task bazında:
  - Çoklu hesap: Task 9.
  - Şifreli önbellek ve çevrimdışı açma: Task 7, 8.
  - Kilit zaman aşımı: Task 9. Uyku ve ekran kilidi tetikleyicileri Plan 3'te.
  - Senkronizasyon: `revision_date` mantığı Task 8. 5 dakikalık zamanlayıcı Plan 3'te.
  - Arama ve öneri: Task 6. URI eşleştirme: Task 4. TOTP: Task 5.
  - Politika ve öğe bayrakları: Task 3, 8. Performans hedefi: Task 6, 10.
- Plan 3'e kalan: Touch ID ile anahtar sarma (çekirdek `export_user_key` / `unlock_with_user_key` sağlar), zamanlayıcılar, sistem olayları, `uniffi` arayüzü.
- Plan 4'e kalan: bağlam toplama (çekirdek `Context` tipini sağlar), doldurma.
- Benim kararım: gizli alanlar arama indeksinde tutulmaz, istenince çözülür. Spec "kasa bellekte çözülmüş durur" diyor. bu karar arama hızını korur ve bellekte açık duran gizli veriyi azaltır.
