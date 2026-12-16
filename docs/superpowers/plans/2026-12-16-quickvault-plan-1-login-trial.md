# QuickVault Plan 1: Rust çekirdeğin temeli ve giriş denemesi

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bitwarden şifrelemesini, giriş akışlarını ve senkronizasyonu Rust'ta yazmak. Sonra tasarımın "ilk teknik deneme" adımını `qv-probe` aracı ile bitwarden.com, bitwarden.eu ve Vaultwarden üzerinde çalıştırıp devam/dur kararı vermek.

**Architecture:** Cargo workspace. `quickvault-core` kütüphanesi şifreleme (`crypto`), sunucu istemcisi (`api`) ve cihaz kimliği (`device`) modüllerini içerir. `qv-probe` ince bir terminal aracıdır ve çekirdeği kullanarak giriş yollarını dener. Entegrasyon testleri Docker içindeki Vaultwarden'a karşı çalışır.

**Tech Stack:** Rust 2021, `tokio`, `reqwest` (rustls), `serde`/`serde_json`, `aes` + `cbc`, `hmac`, `sha2`, `sha1`, `pbkdf2`, `argon2`, `hkdf`, `rsa`, `base64`, `zeroize`, `uuid`, `thiserror`, `url`, `rand`. Araç için `clap`, `rpassword`, `open`. Test için Docker ve `vaultwarden/server` imajı.

**Spec:** `docs/superpowers/specs/2026-12-16-bitwarden-quick-access-design.md`

## Plan dizisi (yol haritası)

Tasarım tek plana sığmaz. Bu yüzden beş plan sırayla yazılır. Her plan çalışan ve test edilen bir parça üretir. Bir sonraki plan, önceki planın sonucuna göre yazılır.

| Plan | İçerik | Ön koşul |
|---|---|---|
| **1 (bu plan)** | Şifreleme, giriş, senkronizasyon, `qv-probe`, ilk teknik deneme ve devam/dur kararı | Yok |
| 2 | Çekirdeğin geri kalanı: çoklu hesap, şifreli önbellek, kilit, arama, URI eşleştirme, TOTP, politika ve öğe bayrakları | Plan 1 "devam" kararı |
| 3 | `uniffi` köprüsü ve Swift uygulaması: menü çubuğu, genel kısayol, panel, giriş ekranları, kopyalama, Touch ID | Plan 2 |
| 4 | Bağlam ve doldurma: öne çıkan uygulama, tarayıcı URL'si, Accessibility ile doldurma, güvenlik kontrolleri | Plan 3 |
| 5 | Dağıtım: imzalama, Sparkle, Homebrew tap, GitHub Actions, README, `SECURITY.md`, günlük giriş testi | Plan 4 |

## Global Constraints

- Uygulama Bitwarden'dan hiçbir onay, kayıt veya anlaşma gerektirmez. Yalnızca resmi açık kaynak Bitwarden istemcilerinin kullandığı API uçları ve istemci kimlikleri (`cli` veya `desktop`) kullanılır.
- `bitwarden://` URL şeması kaydedilmez ve kullanılmaz. SSO dönüşü `http://localhost` ile alınır.
- Cihaz adı (`deviceName`) her zaman `QuickVault`.
- Uygulama kasayı yalnızca okur. Kasa öğelerini değiştiren hiçbir istek gönderilmez. (İzinli istisnalar: giriş ve token istekleri, e-posta 2FA kodu isteği, testlerde yerel Vaultwarden'a hesap kaydı.)
- Çözülmüş veri diske yazılmaz. Anahtar ve şifre tutan tipler `Zeroize` ve `ZeroizeOnDrop` uygular, `Debug` çıktısında değeri göstermez.
- Telemetri yok. Üçüncü taraf sunuculara istek yok (yalnızca kullanıcının seçtiği Bitwarden sunucusu).
- Sunucular: bitwarden.com (US), bitwarden.eu (EU), self-hosted (Vaultwarden dahil).
- KDF: PBKDF2-SHA256 ve Argon2id.
- Lisans: GPL-3.0. Ürün adında "Bitwarden" kelimesi yok.
- Platform: macOS 14 ve üstü. Bu plandaki Rust kodu platformdan bağımsızdır.

## Review Focus

1. **E-posta büyük harf veya boşluk içerir** (`" Ali@Example.com "`): KDF tuzu kırpılmış ve küçük harfli e-posta olmalı. Yoksa doğru şifre ile giriş başarısız olur. Test: Task 2, `master_key_normalizes_email`.
2. **Yanlış şifre, hız sınırı ve bilinmeyen sunucu hatası**: kullanıcı panik veya ham JSON değil, ayrı hata türü görmeli (`InvalidCredentials`, `RateLimited`, `Server`). Test: Task 4, `wrong_password_returns_invalid_credentials` ve `rate_limit_maps_to_rate_limited`.
3. **Self-hosted URL sonunda `/` veya alt yol var** (`https://host/vw/`): uç adresleri `https://host/vw/identity/...` olmalı, çift `/` olmamalı. Test: Task 3, `self_hosted_with_path_and_trailing_slash`.
4. **MAC değeri bozuk EncString**: çözme hata dönmeli, asla düz metin dönmemeli. Test: Task 1, `tampered_mac_is_rejected`.
5. **Yüksek Argon2 bellek ayarı** (örnek 1024 MiB): KDF async çalışma zamanını kilitlememeli. Test: Task 2, `kdf_runs_on_blocking_pool`.

---

## Dosya yapısı

```
Cargo.toml                                   workspace
LICENSE                                      GPL-3.0 metni
crates/quickvault-core/Cargo.toml
crates/quickvault-core/src/lib.rs            modül dışa aktarımı
crates/quickvault-core/src/error.rs          Error enum
crates/quickvault-core/src/crypto/mod.rs
crates/quickvault-core/src/crypto/sym_key.rs     SymmetricKey (enc 32 + mac 32)
crates/quickvault-core/src/crypto/enc_string.rs  EncString ayrıştırma, çözme, şifreleme
crates/quickvault-core/src/crypto/kdf.rs         Kdf, MasterKey, şifre hash'i, genişletme
crates/quickvault-core/src/crypto/asym.rs        RSA özel anahtar, org anahtarı çözme
crates/quickvault-core/src/api/mod.rs
crates/quickvault-core/src/api/environment.rs    sunucu adresleri
crates/quickvault-core/src/api/client.rs         HTTP istemcisi, hata eşleme
crates/quickvault-core/src/api/identity.rs       prelogin, token, 2FA
crates/quickvault-core/src/api/sso.rs            PKCE, localhost dinleyici
crates/quickvault-core/src/api/sync.rs           /sync modelleri
crates/quickvault-core/src/device.rs             cihaz kimliği
crates/quickvault-core/src/session.rs            giriş sonrası anahtar zinciri
crates/quickvault-core/tests/common/mod.rs       Vaultwarden test yardımcıları
crates/quickvault-core/tests/vaultwarden_login.rs
crates/qv-probe/Cargo.toml
crates/qv-probe/src/main.rs
scripts/vaultwarden-up.sh
scripts/vaultwarden-down.sh
docs/trials/2026-12-login-trial.md           deneme raporu
```

---

### Task 1: Workspace, SymmetricKey ve EncString

**Files:**
- Create: `Cargo.toml`, `LICENSE`, `.gitignore`, `crates/quickvault-core/Cargo.toml`, `crates/quickvault-core/src/{lib.rs,error.rs}`, `crates/quickvault-core/src/crypto/{mod.rs,sym_key.rs,enc_string.rs}`
- Test: `crates/quickvault-core/src/crypto/enc_string.rs` içinde `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `pub enum Error` (`thiserror`): `Crypto(&'static str)`, `InvalidEncString(String)`, `MacMismatch`, `UnsupportedEncType(u8)`, `InvalidCredentials`, `NewDeviceVerificationRequired`, `RateLimited`, `Server { status: u16, message: String }`, `Network(String)`, `Sso(String)`. Task 4, `TwoFactorRequired(TwoFactorChallenge)` varyantını ekler.
  - `pub type Result<T> = std::result::Result<T, Error>;`
  - `pub struct SymmetricKey { enc: [u8; 32], mac: [u8; 32] }` — `Zeroize`, `ZeroizeOnDrop`, `Debug` yalnızca `"SymmetricKey(..)"` yazar.
    - `pub fn from_bytes(b: &[u8]) -> Result<SymmetricKey>` — 64 bayt: ilk 32 enc, son 32 mac. Başka uzunluk hata.
    - `pub fn generate() -> SymmetricKey`
    - `pub fn to_bytes(&self) -> Zeroizing<Vec<u8>>`
  - `pub enum EncString { AesCbc256HmacSha256 { iv: [u8;16], data: Vec<u8>, mac: [u8;32] }, Rsa2048OaepSha1 { data: Vec<u8> } }`
    - `impl FromStr for EncString` — biçim `"<type>.<b64>|<b64>|<b64>"`. Tip 2: iv|data|mac. Tip 4: tek parça data. Tip 0, 1, 3, 5, 6 için `UnsupportedEncType(n)`.
    - `impl Display` — aynı biçimi geri yazar.
    - `pub fn decrypt(&self, key: &SymmetricKey) -> Result<Zeroizing<Vec<u8>>>` — önce HMAC-SHA256(mac anahtarı, iv || data) sabit zamanlı karşılaştırılır, sonra AES-256-CBC PKCS7 çözülür.
    - `pub fn decrypt_to_string(&self, key: &SymmetricKey) -> Result<Zeroizing<String>>`
    - `pub fn encrypt(plain: &[u8], key: &SymmetricKey) -> EncString` — rastgele IV. (Testler ve Task 4'teki kayıt yardımcısı için.)

- [ ] **Step 1: Depoyu başlat**

`git init`. Workspace `Cargo.toml` içinde `members = ["crates/*"]`, `resolver = "2"`. `LICENSE` dosyasına GPL-3.0 metnini koy. `.gitignore`: `target/`, `.env`, `*.local.toml`.

- [ ] **Step 2: Başarısız testleri yaz**

```rust
#[test]
fn roundtrip_type2() {
    let key = SymmetricKey::generate();
    let enc = EncString::encrypt(b"hello", &key);
    let s = enc.to_string();
    assert!(s.starts_with("2."));
    let parsed: EncString = s.parse().unwrap();
    assert_eq!(&*parsed.decrypt(&key).unwrap(), b"hello");
}

#[test]
fn tampered_mac_is_rejected() {
    let key = SymmetricKey::generate();
    let mut s = EncString::encrypt(b"secret", &key).to_string();
    let last = s.pop().unwrap();
    s.push(if last == 'A' { 'B' } else { 'A' });
    let parsed: EncString = s.parse().unwrap();
    assert!(matches!(parsed.decrypt(&key), Err(Error::MacMismatch)));
}

#[test]
fn wrong_key_is_rejected() {
    let enc = EncString::encrypt(b"x", &SymmetricKey::generate());
    assert!(matches!(enc.decrypt(&SymmetricKey::generate()), Err(Error::MacMismatch)));
}

#[test]
fn type0_is_unsupported() {
    let r: Result<EncString> = "0.AAAA|AAAA".parse();
    assert!(matches!(r, Err(Error::UnsupportedEncType(0))));
}

#[test]
fn garbage_is_invalid() {
    assert!(matches!("hello".parse::<EncString>(), Err(Error::InvalidEncString(_))));
    assert!(matches!("2.!!|!!|!!".parse::<EncString>(), Err(Error::InvalidEncString(_))));
}

#[test]
fn debug_does_not_leak_key() {
    let key = SymmetricKey::from_bytes(&[7u8; 64]).unwrap();
    assert_eq!(format!("{key:?}"), "SymmetricKey(..)");
}
```

- [ ] **Step 3: Testlerin başarısız olduğunu gör**

Run: `cargo test -p quickvault-core crypto::enc_string`
Expected: derleme hatası (tipler yok).

- [ ] **Step 4: `Error`, `SymmetricKey` ve `EncString` tiplerini yaz**

MAC karşılaştırması için `hmac::Mac::verify_slice` kullan (sabit zamanlı).

- [ ] **Step 5: Testlerin geçtiğini gör**

Run: `cargo test -p quickvault-core crypto::enc_string`
Expected: 6 test PASS.

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat(core): add workspace, SymmetricKey and EncString"
```

---

### Task 2: KDF ve anahtar türetme

**Files:**
- Create: `crates/quickvault-core/src/crypto/kdf.rs`
- Test: aynı dosyada `mod tests`

**Interfaces:**
- Consumes: `SymmetricKey`, `EncString`, `Error` (Task 1)
- Produces:
  - `pub enum Kdf { Pbkdf2 { iterations: u32 }, Argon2id { iterations: u32, memory_mib: u32, parallelism: u32 } }` — `serde` ile sunucu biçiminden okunur (bkz. Task 3).
  - `pub struct MasterKey([u8; 32])` — `Zeroize`, `ZeroizeOnDrop`, gizli `Debug`.
  - `pub fn derive_master_key(password: &str, email: &str, kdf: &Kdf) -> Result<MasterKey>`
    - Tuz: `email.trim().to_lowercase()`.
    - PBKDF2: PBKDF2-HMAC-SHA256(password, tuz, iterations, 32 bayt).
    - Argon2id: tuz = SHA-256(normalize edilmiş e-posta). `m_cost = memory_mib * 1024` KiB, `t_cost = iterations`, `p_cost = parallelism`, çıktı 32 bayt, sürüm 0x13.
  - `pub async fn derive_master_key_async(password: Zeroizing<String>, email: String, kdf: Kdf) -> Result<MasterKey>` — `tokio::task::spawn_blocking` içinde çalışır.
  - `impl MasterKey { pub fn password_hash(&self, password: &str) -> String }` — PBKDF2-HMAC-SHA256(anahtar = master key, tuz = şifre, 1 tur, 32 bayt), standart base64.
  - `impl MasterKey { pub fn stretch(&self) -> SymmetricKey }` — HKDF-Expand-SHA256(PRK = master key, info `"enc"`, 32 bayt) ve (info `"mac"`, 32 bayt).
  - `impl MasterKey { pub fn decrypt_user_key(&self, protected: &EncString) -> Result<SymmetricKey> }` — `stretch()` ile çözer, 64 baytlık sonucu `SymmetricKey` yapar.

- [ ] **Step 1: Başarısız testleri yaz**

Bitwarden'a özel test değerleri için `bitwarden/sdk-internal` deposunda `crates/bitwarden-crypto/src/keys/master_key.rs` ve `kdf.rs` testlerini kaynak al. Oradaki şifre, e-posta, KDF ayarı ve beklenen bayt dizilerini birebir kopyala. Kaynak dosya yolunu ve commit hash'ini test yorumuna yaz.

```rust
#[test] fn pbkdf2_master_key_matches_bitwarden_vector() { /* sdk-internal vektörü */ }
#[test] fn argon2id_master_key_matches_bitwarden_vector() { /* sdk-internal vektörü */ }
#[test] fn password_hash_matches_bitwarden_vector() { /* sdk-internal vektörü */ }
#[test] fn stretch_matches_bitwarden_vector() { /* sdk-internal vektörü */ }

#[test]
fn master_key_normalizes_email() {
    let kdf = Kdf::Pbkdf2 { iterations: 5000 };
    let a = derive_master_key("pw", " Ali@Example.com ", &kdf).unwrap();
    let b = derive_master_key("pw", "ali@example.com", &kdf).unwrap();
    assert_eq!(a.password_hash("pw"), b.password_hash("pw"));
}

#[test]
fn user_key_roundtrip_through_stretched_key() {
    let mk = derive_master_key("pw", "a@b.c", &Kdf::Pbkdf2 { iterations: 5000 }).unwrap();
    let user = SymmetricKey::generate();
    let protected = EncString::encrypt(&user.to_bytes(), &mk.stretch());
    assert_eq!(*mk.decrypt_user_key(&protected).unwrap().to_bytes(), *user.to_bytes());
}

#[tokio::test(flavor = "current_thread")]
async fn kdf_runs_on_blocking_pool() {
    let kdf = Kdf::Argon2id { iterations: 3, memory_mib: 256, parallelism: 4 };
    let ticker = tokio::spawn(async { tokio::time::sleep(std::time::Duration::from_millis(10)).await; 1 });
    let mk = derive_master_key_async(Zeroizing::new("pw".into()), "a@b.c".into(), kdf);
    let (t, k) = tokio::join!(ticker, mk);
    assert_eq!(t.unwrap(), 1);
    assert!(k.is_ok());
}
```

- [ ] **Step 2: Testlerin başarısız olduğunu gör**

Run: `cargo test -p quickvault-core crypto::kdf`
Expected: derleme hatası.

- [ ] **Step 3: `kdf.rs` içindeki tipleri ve fonksiyonları yaz**

- [ ] **Step 4: Testlerin geçtiğini gör**

Run: `cargo test -p quickvault-core crypto::kdf --release`
Expected: 7 test PASS. (Argon2 testleri debug modunda yavaş olduğu için `--release`.)

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(core): add PBKDF2/Argon2id master key derivation"
```

---

### Task 3: Sunucu adresleri ve prelogin

**Files:**
- Create: `crates/quickvault-core/src/api/{mod.rs,environment.rs,client.rs,identity.rs}`
- Test: `environment.rs` ve `client.rs` içinde `mod tests`

**Interfaces:**
- Consumes: `Kdf`, `Error`
- Produces:
  - `pub enum Region { Us, Eu, SelfHosted(Url) }`
  - `pub struct Environment { pub api: Url, pub identity: Url, pub web_vault: Url }`
    - `pub fn from_region(r: &Region) -> Environment`
      - Us: `https://api.bitwarden.com/`, `https://identity.bitwarden.com/`, `https://vault.bitwarden.com/`
      - Eu: `https://api.bitwarden.eu/`, `https://identity.bitwarden.eu/`, `https://vault.bitwarden.eu/`
      - SelfHosted(base): `{base}/api/`, `{base}/identity/`, `{base}/` (sondaki `/` normalize edilir)
  - `pub struct ApiClient { http: reqwest::Client, env: Environment }`
    - `pub fn new(env: Environment) -> ApiClient` — User-Agent `QuickVault/<crate version>`. Zaman aşımı 30 sn.
    - `pub(crate) fn map_error(status: u16, body: &str) -> Error` — kurallar aşağıda.
  - `pub async fn prelogin(&self, email: &str) -> Result<Kdf>` — `POST {identity}accounts/prelogin`, gövde `{"email": "..."}`. 404 dönerse `POST {api}accounts/prelogin` dene (eski Vaultwarden). Yanıt: `kdf` (0 = PBKDF2, 1 = Argon2id), `kdfIterations`, `kdfMemory`, `kdfParallelism`. Alan adları büyük veya küçük harfle başlayabilir (`Kdf` / `kdf`), ikisini de kabul et.

`map_error` kuralları:

| Durum | Sonuç |
|---|---|
| 429 | `RateLimited` |
| 400, gövdede `"error":"invalid_grant"` ve 2FA alanı yok, yeni cihaz mesajı yok | `InvalidCredentials` |
| 400, gövdede `TwoFactorProviders2` | `TwoFactorRequired(..)` (Task 4) |
| 400, `error_description` "new device verification required" içerir (büyük/küçük harf duyarsız) | `NewDeviceVerificationRequired` |
| Diğer | `Server { status, message }` — mesaj `ErrorModel.Message`, `error_description` veya ilk 200 karakter |

- [ ] **Step 1: Başarısız testleri yaz**

```rust
#[test]
fn us_and_eu_urls() {
    let us = Environment::from_region(&Region::Us);
    assert_eq!(us.identity.join("connect/token").unwrap().as_str(), "https://identity.bitwarden.com/connect/token");
    let eu = Environment::from_region(&Region::Eu);
    assert_eq!(eu.api.join("sync").unwrap().as_str(), "https://api.bitwarden.eu/sync");
}

#[test]
fn self_hosted_with_path_and_trailing_slash() {
    for base in ["https://host/vw", "https://host/vw/", "https://host/vw//"] {
        let env = Environment::from_region(&Region::SelfHosted(base.parse().unwrap()));
        assert_eq!(env.identity.join("connect/token").unwrap().as_str(), "https://host/vw/identity/connect/token");
        assert_eq!(env.api.join("sync").unwrap().as_str(), "https://host/vw/api/sync");
    }
}

#[test]
fn rate_limit_maps_to_rate_limited() {
    assert!(matches!(map_error(429, ""), Error::RateLimited));
}

#[test]
fn unknown_error_keeps_message() {
    let e = map_error(500, r#"{"message":"boom"}"#);
    assert!(matches!(e, Error::Server { status: 500, ref message } if message == "boom"));
}

#[test]
fn prelogin_parses_both_casings() {
    let a: PreloginResponse = serde_json::from_str(r#"{"kdf":1,"kdfIterations":3,"kdfMemory":64,"kdfParallelism":4}"#).unwrap();
    let b: PreloginResponse = serde_json::from_str(r#"{"Kdf":0,"KdfIterations":600000}"#).unwrap();
    assert_eq!(Kdf::try_from(a).unwrap(), Kdf::Argon2id { iterations: 3, memory_mib: 64, parallelism: 4 });
    assert_eq!(Kdf::try_from(b).unwrap(), Kdf::Pbkdf2 { iterations: 600000 });
}
```

- [ ] **Step 2: Testlerin başarısız olduğunu gör**

Run: `cargo test -p quickvault-core api::`
Expected: derleme hatası.

- [ ] **Step 3: `Environment`, `ApiClient`, `map_error`, `PreloginResponse` ve `prelogin` yaz**

- [ ] **Step 4: Testlerin geçtiğini gör**

Run: `cargo test -p quickvault-core api::`
Expected: 5 test PASS.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(core): add server environments, error mapping and prelogin"
```

---

### Task 4: Vaultwarden test sunucusu ve şifre ile giriş (2FA dahil)

**Files:**
- Create: `scripts/vaultwarden-up.sh`, `scripts/vaultwarden-down.sh`, `crates/quickvault-core/src/device.rs`, `crates/quickvault-core/tests/common/mod.rs`, `crates/quickvault-core/tests/vaultwarden_login.rs`
- Modify: `crates/quickvault-core/src/api/identity.rs`, `crates/quickvault-core/src/error.rs`

**Interfaces:**
- Consumes: `ApiClient`, `MasterKey`, `Kdf`, `EncString`, `SymmetricKey`
- Produces:
  - `pub struct DeviceIdentity { pub id: Uuid, pub name: String, pub device_type: u8, pub client_id: ClientId }`
    - `pub fn new_random(client_id: ClientId) -> DeviceIdentity` — `name = "QuickVault"`. `ClientId::Cli` için `device_type = 24` (MacOsCLI), `ClientId::Desktop` için `7` (MacOsDesktop).
  - `pub enum ClientId { Cli, Desktop }` — `as_str()` `"cli"` / `"desktop"` döner. Varsayılan `Cli`.
  - `pub enum TwoFactorProvider { Authenticator = 0, Email = 1, Duo = 2, YubiKey = 3, WebAuthn = 7, OrganizationDuo = 6 }` ve bilinmeyen değerler için `Other(u8)`.
  - `pub struct TwoFactorChallenge { pub providers: Vec<TwoFactorProvider>, pub raw: serde_json::Value }` — `raw`, `TwoFactorProviders2` nesnesidir (Duo ve WebAuthn verisi Task 8'de buradan okunur).
  - `pub enum SecondFactor { TwoFactor { provider: TwoFactorProvider, token: String, remember: bool }, NewDeviceOtp(String) }`
  - `pub struct TokenResponse { pub access_token: String, pub refresh_token: String, pub expires_in: u64, pub key: Option<EncString>, pub private_key: Option<EncString>, pub kdf: Option<Kdf>, pub two_factor_remember_token: Option<String> }` — alan adları sunucuda `Key`, `PrivateKey`, `TwoFactorToken`. Gizli alanlar `Zeroizing`.
  - `pub async fn login_password(&self, email: &str, password_hash: &str, device: &DeviceIdentity, second: Option<&SecondFactor>) -> Result<TokenResponse>`
    - `POST {identity}connect/token`, form: `grant_type=password`, `username`, `password` (hash), `scope=api offline_access`, `client_id`, `deviceType`, `deviceIdentifier`, `deviceName`. 2FA için `twoFactorToken`, `twoFactorProvider`, `twoFactorRemember` (0/1). Yeni cihaz için `newDeviceOtp`.
    - Başlık: `Auth-Email: base64url_nopad(email)`, `Device-Type: <device_type>`.
  - `pub async fn send_email_login_code(&self, email: &str, password_hash: &str, device: &DeviceIdentity) -> Result<()>` — `POST {api}two-factor/send-email-login`, gövde `{"email","masterPasswordHash","deviceIdentifier"}`.
  - Test yardımcısı `common::register_user(base: &Url, email: &str, password: &str, kdf: Kdf) -> Result<()>` — yalnızca testlerde. Kullanıcı anahtarını ve RSA anahtar çiftini üretir, `POST {base}/identity/accounts/register` çağırır. 404 dönerse `POST {base}/api/accounts/register` dener.
  - Test yardımcısı `common::vaultwarden_url() -> Option<Url>` — `QV_VAULTWARDEN_URL` ortam değişkeni yoksa `None`. Entegrasyon testleri `None` durumunda atlanır ve bunu yazdırır.

`scripts/vaultwarden-up.sh`: `vaultwarden/server:latest` imajını `127.0.0.1:8099` portunda `SIGNUPS_ALLOWED=true`, `I_REALLY_WANT_VOLATILE_STORAGE=true` ile, `qv-vaultwarden` adı ile başlatır. `/alive` yanıt verene kadar 30 sn bekler. Sonunda `export QV_VAULTWARDEN_URL=http://127.0.0.1:8099` satırını yazdırır. `down.sh` container'ı siler.

- [ ] **Step 1: Başarısız birim testlerini yaz (`identity.rs`)**

```rust
#[test]
fn two_factor_body_maps_to_challenge() {
    let body = r#"{"error":"invalid_grant","TwoFactorProviders":["0","1"],"TwoFactorProviders2":{"0":null,"1":{"Email":"a***@b.c"}}}"#;
    match map_error(400, body) {
        Error::TwoFactorRequired(c) => assert_eq!(c.providers, vec![TwoFactorProvider::Authenticator, TwoFactorProvider::Email]),
        e => panic!("{e:?}"),
    }
}

#[test]
fn new_device_body_maps_to_new_device() {
    let body = r#"{"error":"invalid_grant","error_description":"New device verification required."}"#;
    assert!(matches!(map_error(400, body), Error::NewDeviceVerificationRequired));
}

#[test]
fn device_name_is_quickvault() {
    let d = DeviceIdentity::new_random(ClientId::Cli);
    assert_eq!(d.name, "QuickVault");
    assert_eq!(d.device_type, 24);
}
```

- [ ] **Step 2: Başarısız entegrasyon testlerini yaz (`tests/vaultwarden_login.rs`)**

```rust
#[tokio::test]
async fn password_login_returns_tokens_and_user_key() {
    let Some(base) = common::vaultwarden_url() else { return };
    let email = common::unique_email();
    common::register_user(&base, &email, "correct horse", Kdf::Pbkdf2 { iterations: 600_000 }).await.unwrap();
    let api = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)));
    let kdf = api.prelogin(&email).await.unwrap();
    let mk = derive_master_key("correct horse", &email, &kdf).unwrap();
    let t = api.login_password(&email, &mk.password_hash("correct horse"), &DeviceIdentity::new_random(ClientId::Cli), None).await.unwrap();
    assert!(!t.access_token.is_empty());
    mk.decrypt_user_key(t.key.as_ref().unwrap()).unwrap();
}

#[tokio::test]
async fn wrong_password_returns_invalid_credentials() { /* aynı kayıt, yanlış şifre → Err(InvalidCredentials) */ }

#[tokio::test]
async fn argon2id_account_logs_in() { /* Kdf::Argon2id { iterations: 3, memory_mib: 64, parallelism: 4 } ile kayıt ve giriş */ }
```

- [ ] **Step 3: Testlerin başarısız olduğunu gör**

Run: `./scripts/vaultwarden-up.sh && export QV_VAULTWARDEN_URL=http://127.0.0.1:8099 && cargo test -p quickvault-core`
Expected: derleme hatası.

- [ ] **Step 4: `device.rs`, 2FA tipleri, `login_password`, `send_email_login_code` ve test yardımcılarını yaz**

- [ ] **Step 5: Testlerin geçtiğini gör**

Run: `cargo test -p quickvault-core --release`
Expected: tüm testler PASS. Entegrasyon testleri atlanmadı (çıktıda "skipped" yok).

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat(core): add password login with 2FA and Vaultwarden test fixture"
```

---

### Task 5: API anahtarı ile giriş ve token yenileme

**Files:**
- Modify: `crates/quickvault-core/src/api/identity.rs`, `crates/quickvault-core/tests/vaultwarden_login.rs`

**Interfaces:**
- Consumes: Task 4 tipleri
- Produces:
  - `pub async fn login_api_key(&self, client_id: &str, client_secret: &str, device: &DeviceIdentity) -> Result<TokenResponse>` — form: `grant_type=client_credentials`, `client_id` (biçim `user.<uuid>`), `client_secret`, `scope=api`, `deviceType`, `deviceIdentifier`, `deviceName`.
  - `pub async fn refresh(&self, refresh_token: &str, device: &DeviceIdentity) -> Result<TokenResponse>` — form: `grant_type=refresh_token`, `client_id` (`device.client_id`), `refresh_token`.
  - Test yardımcısı `common::fetch_api_key(base, access_token, password_hash) -> (String, String)` — `POST {base}/api/accounts/api-key` (yalnızca testte).

- [ ] **Step 1: Başarısız testleri yaz**

```rust
#[tokio::test]
async fn api_key_login_then_decrypt_with_master_password() {
    // kayıt → şifre ile giriş → fetch_api_key → login_api_key
    // → prelogin + derive_master_key → decrypt_user_key(t.key) Ok
}

#[tokio::test]
async fn refresh_returns_new_access_token() {
    // giriş → refresh(refresh_token) → access_token boş değil
}

#[tokio::test]
async fn bad_api_key_returns_invalid_credentials() { /* rastgele secret → Err(InvalidCredentials) */ }
```

- [ ] **Step 2: Testlerin başarısız olduğunu gör**

Run: `cargo test -p quickvault-core --test vaultwarden_login`
Expected: derleme hatası.

- [ ] **Step 3: `login_api_key`, `refresh` ve test yardımcısını yaz**

- [ ] **Step 4: Testlerin geçtiğini gör**

Run: `cargo test -p quickvault-core --test vaultwarden_login --release`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(core): add API key login and token refresh"
```

---

### Task 6: Senkronizasyon ve anahtar zinciri

**Files:**
- Create: `crates/quickvault-core/src/api/sync.rs`, `crates/quickvault-core/src/crypto/asym.rs`, `crates/quickvault-core/src/session.rs`
- Modify: `crates/quickvault-core/tests/vaultwarden_login.rs`, `crates/quickvault-core/tests/common/mod.rs`

**Interfaces:**
- Consumes: `ApiClient`, `TokenResponse`, `SymmetricKey`, `EncString`
- Produces:
  - `pub async fn sync(&self, access_token: &str) -> Result<SyncResponse>` — `GET {api}sync?excludeDomains=true`, `Authorization: Bearer`.
  - `pub struct SyncResponse { pub profile: Profile, pub ciphers: Vec<CipherRaw>, pub folders: Vec<FolderRaw>, pub collections: Vec<CollectionRaw>, pub policies: Vec<PolicyRaw> }` — alan adları büyük/küçük harf ile başlayabilir. Bilinmeyen alanlar yok sayılır. Şifreli alanlar `Option<EncString>` olarak kalır, burada çözülmez.
  - `pub struct Profile { pub id: Uuid, pub email: String, pub key: EncString, pub private_key: Option<EncString>, pub organizations: Vec<ProfileOrg> }`
  - `pub struct ProfileOrg { pub id: Uuid, pub name: String, pub key: EncString }` — org anahtarı tip 4 (RSA).
  - `pub struct CipherRaw { pub id: Uuid, pub organization_id: Option<Uuid>, pub r#type: u8, pub name: EncString, pub key: Option<EncString>, pub login: Option<serde_json::Value>, pub card: Option<serde_json::Value>, pub identity: Option<serde_json::Value>, pub secure_note: Option<serde_json::Value>, pub ssh_key: Option<serde_json::Value>, pub fields: Option<serde_json::Value>, pub reprompt: u8, pub view_password: bool, pub revision_date: String }` — tam öğe modeli Plan 2'de yazılır.
  - `pub fn decrypt_private_key(protected: &EncString, user_key: &SymmetricKey) -> Result<RsaPrivateKey>` — PKCS#8 DER.
  - `impl EncString { pub fn decrypt_rsa(&self, key: &RsaPrivateKey) -> Result<Zeroizing<Vec<u8>>> }` — tip 4: RSA-OAEP SHA-1.
  - `pub struct KeyChain { user: SymmetricKey, orgs: HashMap<Uuid, SymmetricKey> }` (`session.rs`)
    - `pub fn build(user_key: SymmetricKey, profile: &Profile) -> Result<KeyChain>` — özel anahtarı çözer, her org anahtarını çözer.
    - `pub fn key_for(&self, cipher: &CipherRaw) -> Result<SymmetricKey>` — org varsa org anahtarı, yoksa kullanıcı anahtarı. `cipher.key` varsa (öğe anahtarı) önce onu bu anahtar ile çözer ve onu döner.
  - Test yardımcısı `common::create_cipher(base, token, user_key, name: &str, org: Option<..>)` — yalnızca testte, `POST {base}/api/ciphers`. Org testi için `common::create_org(..)` — `POST {base}/api/organizations`.

- [ ] **Step 1: Başarısız testleri yaz**

```rust
#[tokio::test]
async fn sync_decrypts_personal_cipher_name() {
    // kayıt → giriş → create_cipher("GitHub") → sync → KeyChain::build
    // → ciphers[0].name.decrypt_to_string(key_for(c)) == "GitHub"
}

#[tokio::test]
async fn sync_decrypts_org_cipher_name() {
    // create_org → org içinde create_cipher("Shared DB") → sync → isim "Shared DB"
}

#[tokio::test]
async fn cipher_with_item_key_decrypts() {
    // öğe anahtarı (cipher.key) ile şifrelenmiş öğe → isim doğru
}

#[test]
fn rsa_oaep_sha1_roundtrip() {
    // rsa::RsaPrivateKey::new(2048) → OAEP SHA-1 şifrele → "4.<b64>" → decrypt_rsa eşit
}
```

- [ ] **Step 2: Testlerin başarısız olduğunu gör**

Run: `cargo test -p quickvault-core`
Expected: derleme hatası.

- [ ] **Step 3: `sync`, modeller, `asym.rs` ve `KeyChain` yaz**

- [ ] **Step 4: Testlerin geçtiğini gör**

Run: `cargo test -p quickvault-core --release`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(core): add sync, RSA org keys and key chain"
```

---

### Task 7: `qv-probe` aracı (şifre ve API anahtarı)

**Files:**
- Create: `crates/qv-probe/Cargo.toml`, `crates/qv-probe/src/main.rs`

**Interfaces:**
- Consumes: Task 3–6'nın herkese açık API'si
- Produces: `qv-probe` ikili dosyası.

Komutlar:

```
qv-probe --server us|eu|<url> [--client cli|desktop] login-password --email <e>
qv-probe --server us|eu|<url> [--client cli|desktop] login-apikey
qv-probe --server ... login-sso --email <e> --org <org identifier>      (Task 8)
```

Davranış:
- Şifre, API secret ve 2FA kodu `rpassword` ile ekrana yazılmadan okunur. Komut satırı argümanı olarak alınmaz.
- 2FA istenirse sağlayıcı listesi gösterilir. Kullanıcı seçer. E-posta seçilirse `send_email_login_code` çağrılır. Kod okunur ve giriş tekrar denenir.
- Yeni cihaz doğrulaması istenirse e-posta kodu okunur ve `NewDeviceOtp` ile tekrar denenir.
- Başarıda yalnızca şu satırlar yazılır: `login: ok`, `kdf: <tür ve parametreler>`, `user key: decrypted`, `orgs: <sayı>`, `ciphers: <sayı>`, `first cipher name decrypted: yes|no`. Hiçbir gizli değer, token veya öğe adı yazılmaz.
- Hata türü tek satırda yazılır (örnek `error: InvalidCredentials`). Çıkış kodu 1.
- Cihaz kimliği `~/Library/Application Support/QuickVault/probe-device.json` dosyasında saklanır. Bu sayede yeni cihaz doğrulaması her çalıştırmada tekrar istenmez. Dosyada yalnızca `id` ve `client_id` var.

- [ ] **Step 1: Başarısız testi yaz**

`crates/qv-probe/tests/cli.rs`: `assert_cmd` ile `qv-probe --server http://127.0.0.1:8099 login-password --email x@y.z` komutu stdin'den yanlış şifre alınca çıkış kodu 1 ve stdout `error: InvalidCredentials` içerir. (`QV_VAULTWARDEN_URL` yoksa atlanır.) `rpassword` TTY yoksa stdin'den okumalı: `rpassword::read_password_from_bufread` ile `QV_PROBE_STDIN=1` ortam değişkeni varsa stdin kullan.

- [ ] **Step 2: Testin başarısız olduğunu gör**

Run: `cargo test -p qv-probe`
Expected: FAIL.

- [ ] **Step 3: `main.rs` yaz**

- [ ] **Step 4: Testin geçtiğini gör ve Vaultwarden'a karşı elle dene**

Run: `cargo test -p qv-probe` → PASS.
Run: `cargo run -p qv-probe -- --server http://127.0.0.1:8099 login-password --email <testte kaydedilen e-posta>` → `login: ok` ve `first cipher name decrypted: yes`.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(probe): add qv-probe for password and API key login trials"
```

---

### Task 8: SSO, Duo ve WebAuthn keşfi

Bu task kısmen keşif işidir. Süre sınırı: SSO için 1 gün, Duo ve WebAuthn için birer gün. Süre dolarsa o yol "çalışmıyor" olarak kaydedilir.

**Files:**
- Create: `crates/quickvault-core/src/api/sso.rs`
- Modify: `crates/qv-probe/src/main.rs`, `crates/quickvault-core/src/api/identity.rs`

**Interfaces:**
- Produces:
  - `pub struct Pkce { pub verifier: Zeroizing<String>, pub challenge: String }` — `pub fn new() -> Pkce`: 64 baytlık rastgele verifier (base64url), challenge = base64url_nopad(SHA-256(verifier)).
  - `pub async fn listen_for_code(ports: RangeInclusive<u16>, state: &str, timeout: Duration) -> Result<(u16, String)>` — `127.0.0.1` üzerinde 8065–8070 aralığında boş ilk portu açar. `GET /?code=..&state=..` isteğini bekler. `state` eşleşmezse `Error::Sso("state mismatch")`. Tarayıcıya "QuickVault: giriş tamamlandı, bu sekmeyi kapatabilirsiniz." yazan basit bir HTML döner.
  - `pub fn sso_url(env: &Environment, client: ClientId, redirect_port: u16, state: &str, challenge: &str, email: &str, org_identifier: &str) -> Url` — `{web_vault}#/sso?clientId=<client>&redirectUri=http%3A%2F%2Flocalhost%3A<port>&state=<state>&codeChallenge=<challenge>&email=<email>&identifier=<org>`.
  - `pub async fn login_sso_code(&self, code: &str, verifier: &str, redirect_port: u16, device: &DeviceIdentity) -> Result<TokenResponse>` — form: `grant_type=authorization_code`, `code`, `code_verifier`, `redirect_uri=http://localhost:<port>`, `scope=api offline_access`, `client_id`, cihaz alanları.

- [ ] **Step 1: PKCE ve dinleyici için başarısız testleri yaz**

```rust
#[test]
fn pkce_challenge_is_sha256_of_verifier() { /* challenge == b64url(sha256(verifier)) */ }

#[tokio::test]
async fn listener_returns_code_and_rejects_bad_state() {
    // listen_for_code(8065..=8070, "s1", 5s) başlat
    // reqwest ile GET http://127.0.0.1:<port>/?code=abc&state=s1 → Ok((port, "abc"))
    // ikinci çağrı: state=wrong → Err(Sso("state mismatch"))
}

#[tokio::test]
async fn listener_skips_busy_port() { /* 8065'i önceden dinle → dönen port 8066 */ }
```

- [ ] **Step 2: Testlerin başarısız olduğunu gör, sonra `sso.rs` yaz, sonra geçtiğini gör**

Run: `cargo test -p quickvault-core api::sso`
Expected: önce derleme hatası, sonra 3 test PASS.

- [ ] **Step 3: `qv-probe login-sso` komutunu ekle**

`open` ile tarayıcıda `sso_url` açılır. Kod alınır, `login_sso_code` çağrılır. 2FA ve yeni cihaz akışları Task 7 ile aynı. Sonra ana şifre istenir ve `decrypt_user_key` çalışır.

- [ ] **Step 4: SSO'yu gerçek bir SSO organizasyonunda dene**

Bu adım için SSO açık bir Bitwarden organizasyonu gerekir. Yoksa adım "test edilemedi" olarak raporlanır. `--client cli` ve `--client desktop` ile ayrı ayrı dene. Sonucu not et: hangi `client_id` `localhost` yönlendirmesini kabul etti.

- [ ] **Step 5: Duo keşfi**

Duo açık bir test hesabı ile `login-password` çalıştır. `TwoFactorChallenge.raw` içindeki Duo verisini (gizli değerleri maskeleyerek) not et. Bitwarden'ın resmi CLI kaynak kodunda (`bitwarden/clients`, `apps/cli`) Duo'nun nasıl işlendiğini incele. `bitwarden://` kullanmadan çalışan bir yol bul: örnek, tarayıcıda Duo sayfası, kullanıcı sonucu koda kopyalar. Çalışırsa `qv-probe`'a ekle. Çalışmazsa nedenini yaz.

- [ ] **Step 6: WebAuthn keşfi**

Aynı yöntem: WebAuthn açık test hesabı, `bitwarden/clients` içinde `webauthn-connector` kodu. `bitwarden://` olmadan sonucu almanın yolunu ara (örnek: connector sayfasının kopyalanabilir token göstermesi veya `localhost` dönüşü). Bulunamazsa "ilk sürümde yok" olarak kaydet.

- [ ] **Step 7: Commit**

```bash
git add -A
git commit -m "feat(core,probe): add SSO localhost flow and document Duo/WebAuthn findings"
```

---

### Task 9: Gerçek sunucularda deneme ve devam/dur raporu

Bu task gerçek hesaplar ister. Şifreleri ve kodları **kullanıcı kendisi** girer. Ajan, gizli değerleri girmez ve görmez.

**Files:**
- Create: `docs/trials/2026-12-login-trial.md`

- [ ] **Step 1: Kullanıcı `qv-probe` aracını şu sunucularda çalıştırır**

| # | Sunucu | Komut | Beklenen |
|---|---|---|---|
| 1 | bitwarden.com | `login-password` (TOTP veya e-posta 2FA, yeni cihaz doğrulaması) | `login: ok` |
| 2 | bitwarden.com | `login-apikey` | `login: ok` |
| 3 | bitwarden.eu | `login-password` | `login: ok` (EU hesabı yoksa "test edilemedi") |
| 4 | Vaultwarden (yerel) | `login-password`, `login-apikey` | `login: ok` |
| 5 | SSO org | `login-sso` | `login: ok` veya "test edilemedi" |
| 6 | Duo hesabı | `login-password` | Task 8 sonucu |
| 7 | WebAuthn hesabı | `login-password` | Task 8 sonucu |

Her satır `--client cli` ile çalıştırılır. `cli` reddedilirse `--client desktop` ile tekrar denenir.

- [ ] **Step 2: Raporu yaz**

`docs/trials/2026-12-login-trial.md` içinde her satır için: tarih, sunucu, `client_id`, sonuç, hata türü. Gizli değer, e-posta ve token yazılmaz.

- [ ] **Step 3: Devam/dur kararını yaz**

Tasarımdaki kural:
- Satır 1 veya 2 başarısız → **DUR**. Raporda neden ve seçenekler.
- Satır 5, 6 veya 7 başarısız → o giriş yolu ilk sürümden çıkar. Tasarım belgesinin 7.1 bölümünü buna göre güncelle.
- Hangi `client_id` kullanılacağı karar olarak yazılır ve tasarım belgesine işlenir.

- [ ] **Step 4: Commit**

```bash
git add docs/
git commit -m "docs: add login trial report and go/no-go decision"
```

- [ ] **Step 5: Kullanıcıya raporu göster ve Plan 2 için onay iste**
