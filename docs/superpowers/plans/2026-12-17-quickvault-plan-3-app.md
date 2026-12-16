# QuickVault Plan 3: `uniffi` köprüsü ve macOS uygulaması

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rust çekirdeği `uniffi` ile Swift'e açmak ve kullanılabilir bir macOS uygulaması yapmak: menü çubuğu simgesi, genel kısayol, arama paneli, öğe detayı, kopyalama, büyük yazı, URL açma, Touch ID, giriş ve kilit ekranları, çoklu hesap, kilit olayları, senkronizasyon ve ayarlar. Bağlama göre öneri ve doldurma Plan 4'tedir.

**Architecture:** Çekirdeğe yönetici seviyesinde bir API ve bir giriş akışı (`LoginFlow`) eklenir. `qv-probe` giriş akışını bu modülden kullanır. Yeni `quickvault-ffi` crate'i `AccountManager` nesnesini bir `Vault` nesnesine sarar. Ağ ve KDF işleri kilit dışında çalışır, durum değişikliği kısa bir kilit içinde yapılır. Swift tarafında iki hedef var: `QuickVaultCore` (üretilen bağlama kodu, Swift 5 modu) ve `QuickVault` (uygulama, Swift 6 modu, SwiftUI ve AppKit). Uygulama `VaultAPI` protokolü üzerinden çekirdeği kullanır. Testler sahte bir `VaultAPI` kullanır.

**Tech Stack:** Rust 2021, `uniffi` 0.33 (proc-macro, `tokio` async), Swift 6.4, Xcode 27, XcodeGen, SwiftUI, AppKit, CryptoKit (`SecureEnclave.P256`), LocalAuthentication, Carbon (`RegisterEventHotKey`), ServiceManagement (`SMAppService`), XCTest.

**Spec:** `docs/superpowers/specs/2026-12-16-bitwarden-quick-access-design.md`
**Önceki plan:** `docs/superpowers/plans/2026-12-16-quickvault-plan-2-core-vault.md` (tamamlandı, açık konular `docs/superpowers/notes/2026-12-17-plan-2-carryover.md`)

## Plan dizisindeki yeri

| Plan | İçerik | Durum |
|---|---|---|
| 1 | Şifreleme, giriş, senkronizasyon, `qv-probe`, deneme | Bitti |
| 2 | Öğe modeli, URI eşleştirme, TOTP, arama, önbellek, kilit, çoklu hesap | Bitti |
| **3 (bu plan)** | `uniffi` köprüsü ve macOS uygulaması (spec özellikleri 1-3, 6-15) | Şimdi |
| 4 | Bağlam (özellik 4) ve doldurma (özellik 5) | Plan 3 sonrası |
| 5 | Dağıtım ve CI | Plan 4 sonrası |

## Global Constraints

- Uygulama Bitwarden'dan hiçbir onay gerektirmez. Yalnızca `client_id=cli` ve resmi API uçları. Her istek `Bitwarden-Client-Version` gönderir. `Bitwarden-Client-Name` asla gönderilmez. `bitwarden://` şeması kaydedilmez.
- Uygulama kasayı yalnızca okur. Öğe oluşturan, değiştiren veya silen hiçbir istek yok.
- Çözülmüş veri diske yazılmaz. Swift tarafı öğe verisini `UserDefaults`, dosya, log veya `print` ile yazmaz. `UserDefaults` yalnızca ayarları tutar (kısayol, süreler, Touch ID açık mı, girişte başlat).
- Gizli değerler (şifre, TOTP tohumu, kart numarası, güvenlik kodu, gizli alanlar, notlar, SSH özel anahtarı, kullanıcı anahtarı) Swift'te yalnızca kullanım anında tutulur. Gösterilen değer panel kapanınca, öğe değişince ve kilitlenince bellekten atılır.
- Hata mesajları gizli değer veya öğe içeriği taşımaz. Rust `Debug` çıktısı değeri göstermez.
- Kilitlenince hesabın bellekteki tüm çözülmüş verisi ve anahtarları silinir. Hata durumunda uygulama kasayı kilitler (spec 9).
- Bozuk tek bir öğe, alan veya organizasyon tüm kasayı kilitlemez (Plan 1 kuralı R15).
- Varsayılan değerler: kısayol `Cmd+Shift+Space`, kilit zaman aşımı 15 dakika, pano temizleme 90 saniye, senkronizasyon aralığı 5 dakika, Touch ID en uzun 14 gün, yeniden şifre sorma onayı 5 dakika (çekirdekte var).
- Performans (spec 8): kısayoldan panele 50 ms altı, tuş vuruşundan sonuca 5 ms altı (10.000 öğe), Touch ID kilit açma 100 ms altı (sistem ekranı hariç), boşta bellek 80 MB altı, boşta CPU yaklaşık %0.
- Platform: macOS 14 ve üstü, Apple Silicon ve Intel (universal). Uygulama `LSUIElement` (Dock simgesi yok).
- Apple Developer hesabı gerekmez. Derleme ad-hoc imza ile çalışır. Keychain yetkisi (entitlement) kullanılmaz.
- Ürün adında "Bitwarden" yok. Arayüz metinleri "for Bitwarden" ifadesini kullanabilir.
- Arayüz metinleri `Localizable.xcstrings` içindedir. Temel dil İngilizce, Türkçe çeviri de eklenir.
- Her kontrolün bir erişilebilirlik etiketi var (VoiceOver).
- Bitwarden'a özel sayısal değerler kaynak kodundan alınır ve yorumda dosya yolu ile belirtilir. Uydurulmaz.
- Her commit mesajı `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` ile biter.
- Lisans GPL-3.0.

## Review Focus

1. **Bütün hesaplar kilitliyken panel açılır:** Beklenen: panel boş liste değil, kilit açma satırı gösterir ve `Enter` kilit açma ekranını açar. Test: Task 7, `testAllLockedShowsUnlockRow`.
2. **Detayda bir şifre görünürken kilit olayı gelir:** Beklenen: görünen değer silinir, panel kilitli duruma geçer. Test: Task 10, `testLockClearsRevealedValues`.
3. **Kopyalamadan sonra başka bir uygulama panoya yazar:** Beklenen: 90 saniye sonra pano temizlenmez, diğer uygulamanın verisi kalır. Test: Task 8, `testClearKeepsForeignContent`.
4. **Senkronizasyon sürerken hesap kilitlenir veya silinir:** Beklenen: çökme yok. Yenilenen refresh token diske yazılır. Silinen hesap için veri yazılmaz. Test: Task 1, `sync_apply_after_lock_keeps_rotated_token` ve `sync_apply_after_remove_is_unknown_account`.
5. **Kısayol başka bir uygulamada kayıtlı:** Beklenen: uygulama çalışmaya devam eder. Menü ve ayarlar "kısayol kaydedilemedi" mesajını gösterir. Panel menüden açılır. Test: Task 6, `testRegistrationFailureIsReported`.

---

## Dosya yapısı

```
crates/quickvault-core/src/
  account/manager.rs        (değişir) yönetici seviyesi API, onaylar, sync bölme
  account/account.rs        (değişir) sync_begin / sync_apply, pub(crate) temizliği
  account/login.rs          (yeni) LoginFlow: giriş, 2FA, Duo, WebAuthn, SSO
  store/device.rs           (yeni) cihaz kimliği dosyası
crates/qv-probe/src/main.rs (değişir) giriş akışı core LoginFlow kullanır
crates/quickvault-ffi/      (yeni) uniffi nesneleri: Vault, Login, kayıtlar, hatalar
crates/uniffi-bindgen/      (yeni) bağlama üretici ikili
scripts/build-core.sh       (yeni) universal statik kütüphane, Swift bağlaması, XCFramework
app/project.yml             XcodeGen tanımı
app/QuickVaultCore/         üretilen bağlama (git dışı) ve Info.plist
app/QuickVault/
  App/                      AppDelegate, AppState, Settings
  Core/                     VaultAPI protokolü, VaultService (gerçek), modeller
  MenuBar/                  StatusItemController
  Hotkey/                   HotKey (Carbon), KeyCombo, kaydedici görünüm
  Panel/                    SearchPanel (NSPanel), PanelController, SearchModel, görünümler
  Actions/                  Clipboard, LargeTypeWindow, URL açma, reprompt
  Biometrics/               BiometricUnlock (Secure Enclave)
  Lifecycle/                LockMonitor, SyncScheduler
  Accounts/                 LoginModel, LoginWindow, UnlockModel, UnlockWindow
  Settings/                 SettingsWindow
  Localizable.xcstrings
app/QuickVaultTests/        XCTest, sahte VaultAPI
docs/trials/2026-12-app-trial.md (Task 12)
```

`app/QuickVault.xcodeproj` ve `app/QuickVaultCore/Generated/` git dışıdır. `xcodegen generate` ve `scripts/build-core.sh` bunları üretir.

## Ortak komutlar

- Rust: `cargo test --workspace --release` ve `cargo clippy --workspace --all-targets -- -D warnings`. Vaultwarden testleri için önce `scripts/vaultwarden-up.sh`, sonra `QV_VAULTWARDEN_URL=http://127.0.0.1:8099` ekle.
- Swift: `cd app && xcodegen generate && xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -destination 'platform=macOS' test`. Bu komut aşağıda `APP_TEST` adıyla geçer. Belirli bir test: `APP_TEST -only-testing:QuickVaultTests/<Sınıf>/<test>`.

---

### Task 0: Universal derleme hedefi

**Files:**
- Create: `rust-toolchain.toml`

- [ ] **Step 1:** `rustup target add x86_64-apple-darwin` çalıştır.
- [ ] **Step 2:** `rust-toolchain.toml` dosyasına kanalı (`stable`) ve hedefleri (`aarch64-apple-darwin`, `x86_64-apple-darwin`) yaz.
- [ ] **Step 3:** `cargo build --release -p quickvault-core --target x86_64-apple-darwin` başarılı olmalı.
- [ ] **Step 4: Commit** — `build: pin toolchain with both macOS targets`

---

### Task 1: Yönetici seviyesi çekirdek API ve bölünmüş senkronizasyon

Plan 2 notundaki "Plan 3 Task 0" maddesinin API kısmı. Amaç: FFI katmanı yalnızca `AccountManager` kullanır, `Account` nesnesine doğrudan erişmez. Uzun işler (KDF, ağ) yöneticinin kilidi dışında çalışır.

**Files:**
- Modify: `crates/quickvault-core/src/account/manager.rs`, `account/account.rs`, `account/mod.rs`
- Modify: `crates/qv-probe/src/main.rs` (yeni API'ye geçer)
- Test: aynı dosyalardaki `#[cfg(test)]` modülleri, `crates/quickvault-core/tests/vaultwarden_account.rs`

**Interfaces:**
- Consumes: Plan 2 `Account`, `AccountStore`, `SearchIndex`, `RepromptGrant`, `MasterKey`, `derive_master_key_async`
- Produces (hepsi `AccountManager` üzerinde):
  - `pub fn unlock_params(&self, id: Uuid) -> Result<UnlockParams>` — `UnlockParams { email: String, kdf: Kdf }` (KDF girdisi, gizli değer yok).
  - `pub fn unlock_with_master_key(&mut self, id: Uuid, key: &MasterKey) -> Result<()>` — açar ve `refresh_index` çağırır. Yanlış anahtar `InvalidCredentials`.
  - `pub fn unlock_with_user_key(&mut self, id: Uuid, key: SymmetricKey) -> Result<()>` — Touch ID yolu, aynı kurallar.
  - `pub fn export_user_key(&self, id: Uuid) -> Result<Zeroizing<Vec<u8>>>`
  - `pub fn item(&self, id: ItemId) -> Result<ItemSummary>` — kopya. Kilitli hesap `Locked`.
  - `pub fn reveal(&self, id: ItemId, field: FieldRef, purpose: RevealPurpose) -> Result<Zeroizing<String>>` — saklanan onayı kullanır.
  - `pub fn totp(&self, id: ItemId) -> Result<(Zeroizing<String>, u64)>` — saat yöneticinin saatidir.
  - `pub fn verify_master_key(&mut self, account: Uuid, key: &MasterKey) -> Result<()>` ve `pub fn verify_user_key(&mut self, account: Uuid, key: &SymmetricKey) -> Result<()>` — başarılı olunca onayı o hesap için saklar.
  - `pub fn record_use(&mut self, id: ItemId) -> Result<()>` — saat yöneticinin saatidir (M11).
  - `pub fn sync_begin(&mut self, id: Uuid) -> Result<SyncJob>` ve `pub fn sync_apply(&mut self, done: SyncDone) -> Result<SyncOutcome>`
  - `impl SyncJob { pub async fn run(self, client: &ApiClient) -> SyncDone }` — kilit gerektirmez, `Send`.
  - `pub fn add(&mut self, account: Account) -> Result<Uuid>` — artık `async` değil (içinde `await` yoktu).
  - `Account::lock`, `Account::sync` ve `AccountManager::account_mut` artık `pub(crate)` (M12).

- [ ] **Step 1: Başarısız testleri yaz**

`manager.rs` testleri (sahte saat, `create_from_login` yerine mevcut test yardımcıları):
`unlock_with_master_key_indexes_items`, `wrong_master_key_is_invalid_credentials`, `reveal_reprompt_item_needs_verify`, `grant_is_dropped_on_lock` (doğrula, kilitle, aç, tekrar `reveal` → `RepromptRequired`), `grant_of_other_account_does_not_count`, `item_of_locked_account_is_locked`, `search_limit_counts_only_unlocked_hits` (M10: kilitli hesabın eski öğeleri limitten yemez), `record_use_uses_manager_clock`.

Bölünmüş senkronizasyon testleri (yerel sahte sunucu, Plan 2 testlerindeki gibi):
`sync_job_runs_without_manager_borrow` (derleme testi: `SyncJob::run` future'ı `Send` ve `'static`), `sync_apply_updates_index`, `sync_apply_after_lock_keeps_rotated_token` (iş çalışırken hesap kilitlenir, yeni refresh token diskte, kasa verisi uygulanmaz, sonuç `Locked`), `sync_apply_after_remove_is_unknown_account` (hiç dosya yazılmaz), `sync_apply_after_relock_and_unlock_drops_stale_vault` (kilit dönemi değişti: token yazılır, kasa uygulanmaz).

- [ ] **Step 2:** `cargo test -p quickvault-core --release account::manager` → FAIL (fonksiyonlar yok).

- [ ] **Step 3: Uygula**

`SyncJob` şunları taşır: hesap kimliği, kilit dönemi (`unlock_epoch: u64`, her açılışta artar), cihaz, kayıtlı revizyon, kullanıcı kimliği, erişim token'ı, refresh token ve kullanıcı anahtarının bir kopyası (`Zeroize`). `run` Plan 2 `sync` mantığını yapar: revizyon, gerekirse tam sync, 401'de bir kez yenileme. Diske yazmaz. `SyncDone` yeni token'ları, yeni revizyonu ve (değiştiyse) ham kasa verisini taşır. `sync_apply` kuralları:
  1. Hesap listede yok → `UnknownAccount`, hiçbir şey yazılmaz.
  2. Yeni refresh token varsa her durumda yazılır. Hesap kilitliyse durum dosyası işin anahtar kopyası ile açılır, token değiştirilir, kaydedilir.
  3. Hesap kilitli veya kilit dönemi farklı → kasa uygulanmaz, `Locked` döner.
  4. Aksi halde Plan 2 `sync` uygulama adımları (KeyRotated kontrolü, `save_vault`, başlık, `Unlocked::new`) ve `refresh_index`.

Onaylar `HashMap<Uuid, RepromptGrant>` içinde tutulur. `lock`, `lock_all`, `tick` ve `remove` ilgili onayı siler. Birleşik kullanım istatistiği bir önbellekte tutulur, `record_use`, kilit ve açılışta yenilenir (Plan 2 ertelenen notu).

`qv-probe` yeni API'yi kullanır. `account_mut` çağrıları kalkar.

- [ ] **Step 4:** `cargo test --workspace --release` ve Vaultwarden ile aynı komut → PASS. `cargo clippy --workspace --all-targets -- -D warnings` → exit 0.
- [ ] **Step 5: Commit** — `feat(core): manager-level API, grants and split sync`

---

### Task 2: Plan 2'den kalan çekirdek düzeltmeleri

Kaynak: `docs/superpowers/notes/2026-12-17-plan-2-carryover.md`. Bu görev yalnızca aşağıdaki maddeleri yapar. Diğer ertelenen maddeler not dosyasında kalır.

**Files:**
- Modify: `crates/quickvault-core/src/account/account.rs`, `account/policy.rs`, `vault/decrypt.rs`, `store/account_store.rs`, `vault/search.rs`
- Test: aynı dosyalardaki test modülleri

**Interfaces:**
- Produces:
  - `ItemSummary` yeni alanlar (M3): `has_notes: bool`, `card_fields: Vec<FieldRef>`, `identity_fields: Vec<IdentityFieldName>`, `has_ssh_private_key: bool`. Değeri olan alanlar listelenir, değer listelenmez.
  - `pub enum TimeoutAction { Lock, LogOut }` ve `Account::policy_timeout_action(&self) -> Option<TimeoutAction>` (M13). Politika tipi ve veri biçimi `bitwarden/server` kaynağından alınır (`PolicyType.cs`, `MaximumVaultTimeout` verisi `action`).
  - `AccountManager::tick` dönüş tipi: `Vec<(Uuid, TimeoutAction)>`.

- [ ] **Step 1: Başarısız testleri yaz**

`summary_lists_present_fields_only` (M3), `timeout_action_logout_is_read`, `tick_reports_logout_action`, `resume_session_of_other_user_is_invalid_credentials` (JWT `sub` başka kullanıcı → `InvalidCredentials`, başlık değişmez), `rotation_without_private_key_keeps_old_vault` (profilde özel anahtar yok ve yeni korumalı anahtar eski şifreyle açılmıyor → `KeyRotated`, kasa eski verisiyle açık kalır, başlık değişmez), `newer_header_version_is_skipped_not_deleted` (M9: `version: 2` başlık listede yok, dosyaları silinmez), `orphan_dir_without_header_is_removed_on_load` (60 saniyeden eski), `profile_only_fallback_reads_kdf_by_prelogin`, `last_sync_revision_in_sealed_state` (M8: revizyon başlıkta değil şifreli durumda).

- [ ] **Step 2:** `cargo test -p quickvault-core --release` → yeni testler FAIL.
- [ ] **Step 3: Uygula.** `LogOut` eylemi: yönetici hesabı kilitler ve hesabın token'larını siler. Hesap listede kalır. Sonraki açılış `SessionExpired` verir ve uygulama yeniden giriş ister.
- [ ] **Step 4:** Tüm Rust testleri ve clippy → PASS.
- [ ] **Step 5: Commit** — `fix(core): close Plan 2 carry-over items for the app`

---

### Task 3: Çekirdekte giriş akışı (`LoginFlow`)

`qv-probe` içindeki giriş düzeni (2FA seçimi, e-posta kodu kuralları, Duo, WebAuthn, yeni cihaz kodu, SSO) çekirdeğe taşınır. Uygulama ve `qv-probe` aynı kodu kullanır.

**Files:**
- Create: `crates/quickvault-core/src/account/login.rs`, `crates/quickvault-core/src/store/device.rs`
- Modify: `crates/qv-probe/src/main.rs` (yerel giriş fonksiyonları silinir, `LoginFlow` kullanılır)
- Test: `login.rs` test modülü, `crates/quickvault-core/tests/vaultwarden_login.rs` (mevcut testler yeni API ile)

**Interfaces:**
- Produces:
  - `pub fn load_or_create_device(root: &Path, client: ClientId) -> Result<DeviceIdentity>` — `<root>/device.json`, `0600`, içerik yalnızca `id` ve `client_id`.
  - `pub struct LoginFlow` — `pub fn new(region: Region, device: DeviceIdentity) -> Result<LoginFlow>`
    - `pub async fn start_password(&mut self, email: &str, password: Zeroizing<String>) -> Result<LoginStep>`
    - `pub async fn start_api_key(&mut self, client_id: &str, client_secret: Zeroizing<String>) -> Result<LoginStep>` — sonraki adım `NeedsMasterPassword`.
    - `pub async fn start_sso(&mut self, identifier: &str, email: Option<&str>) -> Result<Url>` — dinleyiciyi bağlar, açılacak adresi döner.
    - `pub async fn wait_sso(&mut self) -> Result<LoginStep>` — 5 dakika zaman aşımı (Plan 1 değeri).
    - `pub async fn submit_two_factor(&mut self, provider: TwoFactorProvider, token: Zeroizing<String>) -> Result<LoginStep>`
    - `pub async fn send_email_code(&mut self) -> Result<()>`
    - `pub fn duo_url(&self, provider: TwoFactorProvider) -> Result<Url>` ve `pub fn parse_duo_result(pasted: &str) -> Result<Zeroizing<String>>`
    - `pub fn webauthn_url(&self) -> Result<Url>` ve `pub fn parse_webauthn_result(pasted: &str) -> Result<Zeroizing<String>>`
    - `pub async fn submit_new_device_code(&mut self, code: Zeroizing<String>) -> Result<LoginStep>`
    - `pub async fn submit_master_password(&mut self, password: Zeroizing<String>) -> Result<LoginStep>` — API key ve SSO yolu.
    - `pub async fn finish(self, store: &AccountStore) -> Result<Account>` — yalnızca `LoginStep::Done` sonrası. `Account::create_from_login` çağırır.
  - `pub enum LoginStep { NeedsTwoFactor { providers: Vec<TwoFactorProvider>, email_sent_by_server: bool, self_hosted_webauthn: bool }, NeedsNewDeviceCode, NeedsMasterPassword, Done }`
  - Desteklenen sağlayıcılar: Authenticator, Email, Duo, OrganizationDuo, WebAuthn. Hiçbiri yoksa `Error::Protocol("unsupported two-factor provider")`.
  - `pub fn AccountManager::resume_session_with(&mut self, account: Uuid, done: LoginDone) -> Result<()>` — `SessionExpired` sonrası aynı kullanıcı ile yeniden giriş. `LoginDone` `LoginFlow::into_done(self) -> Result<LoginDone>` ile alınır (e-posta, KDF, ana anahtar ve token). İçeride Plan 2 `Account::resume_session` mantığı çalışır. KDF burada tekrar çalışmaz.

- [ ] **Step 1: Başarısız testleri yaz**

`login.rs`: probe'daki Duo ve WebAuthn ayrıştırma testleri buraya taşınır (aynı adlar, aynı değerler). Yeni testler: `two_factor_then_new_device_sends_both` (Combined), `email_only_challenge_reports_server_sent`, `unsupported_providers_fail`, `api_key_asks_master_password`, `finish_before_done_is_protocol_error`, `device_file_keeps_id_and_is_0600`.
Vaultwarden: mevcut `vaultwarden_login.rs` testleri `LoginFlow` ile çalışır. Yeni test: `login_flow_password_creates_account`.

- [ ] **Step 2:** `cargo test -p quickvault-core --release account::login` → FAIL.
- [ ] **Step 3: Uygula.** Mantık `qv-probe` içindeki `login_with_second_factor`, `second_factor_token`, `build_second`, `duo_auth_url`, `webauthn_connector_url` ile aynıdır. Fark: kullanıcıdan girdi okumaz, bir sonraki adımı döner. En fazla tur sayısı probe'daki `MAX_SECOND_FACTOR_ROUNDS` değeridir. Probe ekrana yazma ve girdi okuma işini yapmaya devam eder. Probe CLI testleri değişmeden geçer.
- [ ] **Step 4:** Tüm Rust testleri (Vaultwarden dahil) ve clippy → PASS.
- [ ] **Step 5: Commit** — `refactor(core): move the login flow from qv-probe into the core`

---

### Task 4: `quickvault-ffi` crate'i ve derleme betiği

**Files:**
- Create: `crates/quickvault-ffi/Cargo.toml`, `crates/quickvault-ffi/src/lib.rs`, `src/vault.rs`, `src/login.rs`, `src/types.rs`, `src/error.rs`
- Create: `crates/uniffi-bindgen/Cargo.toml`, `crates/uniffi-bindgen/src/main.rs` (`uniffi::uniffi_bindgen_main()`)
- Create: `scripts/build-core.sh`
- Modify: `.gitignore` (`app/QuickVaultCore/Generated/`, `app/QuickVault.xcodeproj/`, `build/`)

**Interfaces:**
- Consumes: Task 1 ve Task 3 API'leri.
- Produces (Swift'te görünen adlar, `uniffi` proc-macro ile):
  - `crate-type = ["staticlib", "cdylib", "lib"]`, `uniffi = { version = "0.33", features = ["tokio"] }`. Async fonksiyonlar `#[uniffi::export(async_runtime = "tokio")]`.
  - Kimlikler metin olarak geçer: `account_id: String` (UUID), `ItemRef { account_id: String, cipher_id: String }`. Geçersiz UUID → `VaultError::UnknownAccount` veya `UnknownItem`.
  - `VaultError` (`uniffi::Error`, düz enum): `Locked`, `InvalidCredentials`, `RepromptRequired`, `PasswordHidden`, `SessionExpired`, `KeyRotated`, `AccountExists`, `UnknownAccount`, `UnknownItem`, `RateLimited`, `InsecureServerUrl`, `NoMasterPasswordKey`, `Network { message }`, `Server { status, message }`, `Other { message }`. `TwoFactorRequired` ve `NewDeviceVerificationRequired` dışarı çıkmaz, `LoginStep` olur.
  - `Vault` nesnesi (`Arc`, iç kilit `std::sync::Mutex<AccountManager>`):
    - `constructor new(root_dir: String) -> Result<Vault, VaultError>`
    - `accounts() -> Vec<AccountView>` — `AccountView { id, email, server_label, unlocked }`. `server_label`: `"US"`, `"EU"` veya self-hosted sunucunun host adı.
    - `async unlock_password(account_id, password: String)` — parametreler kilit içinde alınır, KDF kilit dışında, açma kilit içinde.
    - `unlock_user_key(account_id, key: Vec<u8>)`, `export_user_key(account_id) -> Vec<u8>`
    - `lock(account_id)`, `lock_all()`, `remove_account(account_id)`
    - `async sync(account_id) -> SyncReport` — `sync_begin` kilit içinde, `run` kilit dışında, `sync_apply` kilit içinde. `SyncReport { changed, items, skipped, failed_orgs }`.
    - `search(query: String, limit: u32) -> Vec<ItemRow>` — senkron. `ItemRow { item: ItemRef, account_label, kind, name, subtitle, first_host, favorite, reprompt, has_totp }`.
    - `item(item: ItemRef) -> ItemDetail` — `ItemDetail { row, uris: Vec<UriView>, fields: Vec<FieldView>, view_password }`. `FieldView { field: FieldKey, label, sensitivity: Sensitivity, copyable: bool }`. `FieldKey` Rust `FieldRef` ile birebir eşleşir.
    - `reveal(item, field: FieldKey, purpose: Purpose) -> String`
    - `totp(item) -> TotpCode` — `TotpCode { code, seconds_left }`
    - `async verify_password(account_id, password: String)`, `verify_user_key(account_id, key: Vec<u8>)`
    - `record_use(item)`, `touch()`, `tick() -> Vec<TimedOut>` — `TimedOut { account_id, log_out: bool }`
    - `set_timeout_minutes(minutes: u32)`
    - `async resume_session(account_id, login: Arc<Login>)`
  - `Login` nesnesi: `constructor new(vault: Arc<Vault>, server: ServerChoice)` — `ServerChoice { Us, Eu, SelfHosted { url } }`. Yöntemler Task 3 `LoginFlow` ile aynıdır (`start_password`, `start_api_key`, `start_sso` → `String` adres, `wait_sso`, `submit_two_factor`, `send_email_code`, `duo_url`, `submit_duo_result(pasted)`, `webauthn_url`, `submit_webauthn_result(pasted)`, `submit_new_device_code`, `submit_master_password`, `finish() -> String` hesap kimliği). İç kilit `tokio::sync::Mutex<Option<LoginFlow>>`. `finish` hesabı `Vault` yöneticisine ekler.
  - Gizli `String` değerleri Rust tarafında `Zeroizing` içine alınır. Swift'e dönen değer bir kopyadır. Bu sınır belgelenir (`lib.rs` modül yorumu).
- `scripts/build-core.sh [debug|release]`:
  1. `cargo build -p quickvault-ffi --target aarch64-apple-darwin` ve `x86_64-apple-darwin` (profil parametreye göre).
  2. `lipo -create` ile `build/libquickvault_ffi.a` (universal).
  3. `cargo run -p uniffi-bindgen -- generate --library <aarch64 dylib> --language swift --out-dir app/QuickVaultCore/Generated`.
  4. Başlık ve `module.modulemap` dosyalarını `build/include/` altına taşır, modül adı `quickvault_ffiFFI`.
  5. `xcodebuild -create-xcframework -library build/libquickvault_ffi.a -headers build/include -output build/QuickVaultFFI.xcframework` (önce eskisini siler).

- [ ] **Step 1: Başarısız testleri yaz** (`crates/quickvault-ffi/src/*.rs` test modülleri, geçici kök klasör)

`new_vault_on_empty_root_has_no_accounts`, `bad_uuid_is_unknown_account`, `error_mapping_keeps_no_secret` (her `VaultError` metni için `Server` dışında sabit metin), `search_on_locked_vault_is_empty`, `field_key_round_trips_every_field_ref`, `sync_does_not_hold_lock_during_network` (sahte sunucu yanıtı bekletilir, bu sırada `search` 50 ms içinde döner).
Vaultwarden: `crates/quickvault-ffi/tests/vaultwarden_ffi.rs` — `login_then_search_then_reveal` (Login ile giriş, `finish`, `search`, `reveal` şifre).

- [ ] **Step 2:** `cargo test -p quickvault-ffi --release` → FAIL.
- [ ] **Step 3: Uygula.**
- [ ] **Step 4:** `cargo test --workspace --release` (Vaultwarden dahil), clippy, ve `scripts/build-core.sh release` → `build/QuickVaultFFI.xcframework` ve `app/QuickVaultCore/Generated/quickvault_ffi.swift` oluşur. `lipo -info build/libquickvault_ffi.a` çıktısında `x86_64 arm64` var.
- [ ] **Step 5: Commit** — `feat(ffi): expose the vault and the login flow through uniffi`

---

### Task 5: Uygulama iskeleti, menü çubuğu ve `VaultAPI`

**Files:**
- Create: `app/project.yml`, `app/QuickVault/App/QuickVaultApp.swift`, `App/AppDelegate.swift`, `App/AppState.swift`, `App/Settings.swift`, `Core/VaultAPI.swift`, `Core/VaultService.swift`, `MenuBar/StatusItemController.swift`, `Localizable.xcstrings`, `Info.plist`
- Create: `app/QuickVaultCore/Info.plist`
- Create: `app/QuickVaultTests/FakeVault.swift`, `app/QuickVaultTests/SettingsTests.swift`, `app/QuickVaultTests/StatusMenuTests.swift`

**Interfaces:**
- Consumes: Task 4 üretilen Swift tipleri (`Vault`, `Login`, `ItemRow`, `ItemDetail`, `VaultError`, ...).
- Produces:
  - `project.yml`: hedef `QuickVaultCore` (framework, Swift 5 modu, kaynak `QuickVaultCore/Generated`, bağımlılık `build/QuickVaultFFI.xcframework`, ön derleme betiği `../scripts/build-core.sh $(CONFIGURATION == Release ? release : debug)`), hedef `QuickVault` (uygulama, Swift 6 modu, `MACOSX_DEPLOYMENT_TARGET = 14.0`, `ARCHS = arm64 x86_64`, `LSUIElement = YES`, bundle id `org.quickvault.QuickVault`, ad-hoc imza `CODE_SIGN_IDENTITY = "-"`), hedef `QuickVaultTests`.
  - `protocol VaultAPI: Sendable` — Task 4 `Vault` yöntemlerinin aynısı, Swift adlarıyla, `async throws`. `VaultService` gerçek `Vault` nesnesini sarar ve senkron Rust çağrılarını ana iş parçacığında, async olanları `Task` içinde çalıştırır. Arama ana iş parçacığında senkron çalışır (5 ms bütçesi).
  - `@MainActor final class AppState: ObservableObject` — `accounts: [AccountView]`, `hotkeyStatus`, `syncStatus`, `lastError: UserFacingError?`. Diğer bileşenler buna bağlanır.
  - `struct Settings` (`UserDefaults`): `hotkey: KeyCombo` (varsayılan Cmd+Shift+Space), `lockTimeoutMinutes: Int = 15`, `clipboardSeconds: Int = 90`, `touchIDEnabled: Bool = false`, `startAtLogin: Bool = false`.
  - Menü: hesap satırları (e-posta, sunucu etiketi, kilit durumu), "Open QuickVault" (kısayol yazılı), "Lock All", "Sync Now", "Add Account…", "Settings…", "Quit". Simge kilit durumuna göre değişir (`lock.fill` / `lock.open.fill`, SF Symbols).
  - Kök klasör: `~/Library/Application Support/QuickVault/store`.

- [ ] **Step 1: Başarısız testleri yaz**

`SettingsTests`: `testDefaults` (değerler Global Constraints ile aynı), `testRoundTrip`. `StatusMenuTests` (sahte `VaultAPI` ile): `testMenuListsAccountsWithLockState`, `testLockAllCallsVault`, `testIconShowsUnlockedWhenAnyAccountOpen`.

- [ ] **Step 2:** `scripts/build-core.sh debug` ve `APP_TEST` → derleme veya test FAIL.
- [ ] **Step 3: Uygula.**
- [ ] **Step 4:** `APP_TEST` → PASS. `xcodebuild ... -configuration Release build` başarılı. `lipo -info` uygulama ikilisinde `x86_64 arm64`.
- [ ] **Step 5: Commit** — `feat(app): app skeleton, menu bar item and vault service`

---

### Task 6: Genel kısayol ve panel kabuğu

**Files:**
- Create: `app/QuickVault/Hotkey/KeyCombo.swift`, `Hotkey/HotKey.swift`, `Hotkey/HotKeyRecorder.swift`, `Panel/SearchPanel.swift`, `Panel/PanelController.swift`
- Test: `app/QuickVaultTests/KeyComboTests.swift`, `HotKeyTests.swift`, `PanelControllerTests.swift`

**Interfaces:**
- Produces:
  - `struct KeyCombo: Codable, Equatable` — `keyCode: UInt32`, `modifiers: NSEvent.ModifierFlags` (ham değer), `displayString` (`⇧⌘Space` biçimi). Değiştiricisiz kombinasyon geçersizdir.
  - `final class HotKey` — `init(combo:handler:) throws(HotKeyError)`. Carbon `RegisterEventHotKey` kullanır. Accessibility izni istemez. Kayıt hatası `HotKeyError.registrationFailed(OSStatus)` olur ve `AppState.hotkeyStatus` alanına yazılır.
  - `final class SearchPanel: NSPanel` — stil `.nonactivatingPanel`, `.fullSizeContentView`, başlık yok, `level = .floating`, `collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]`, `canBecomeKey = true`, `hidesOnDeactivate = false`. Boyut 760×460 (benim kararım). Ana ekranın ortasında, üst kenardan ekran yüksekliğinin %20'si aşağıda açılır.
  - `@MainActor final class PanelController` — `toggle()`, `show()`, `hide()`. Panel uygulama açılışında bir kez oluşturulur ve gizli tutulur (50 ms hedefi). `Esc` ve `resignKey` paneli gizler. Panel açılınca `vault.touch()` çağrılır.
  - Kısayol açılış süresi `os_signpost` ile ölçülür (ad `PanelShow`).

- [ ] **Step 1: Başarısız testleri yaz**

`KeyComboTests`: `testDefaultIsCmdShiftSpace`, `testDisplayString`, `testComboWithoutModifierIsInvalid`, `testCodableRoundTrip`. `HotKeyTests`: `testRegistrationFailureIsReported` (aynı kombinasyonu iki kez kaydet, ikincisi `registrationFailed` verir ve `AppState.hotkeyStatus` hata durumundadır). `PanelControllerTests`: `testToggleShowsThenHides`, `testResignKeyHides`, `testShowTouchesVault`, `testPanelIsCreatedOnce`.

- [ ] **Step 2:** `APP_TEST` → FAIL.
- [ ] **Step 3: Uygula.** Ayarlarda kısayol değişince eski kayıt kaldırılır, yenisi kaydedilir. Yeni kayıt başarısızsa eski kısayol geri yüklenir.
- [ ] **Step 4:** `APP_TEST` → PASS.
- [ ] **Step 5: Commit** — `feat(app): global hotkey and non-activating panel`

---

### Task 7: Arama listesi, öğe detayı ve klavye

**Files:**
- Create: `app/QuickVault/Panel/SearchModel.swift`, `Panel/SearchView.swift`, `Panel/ResultRowView.swift`, `Panel/DetailView.swift`, `Panel/FooterHintsView.swift`
- Test: `app/QuickVaultTests/SearchModelTests.swift`

**Interfaces:**
- Consumes: `VaultAPI.search`, `VaultAPI.item`, `AppState`
- Produces:
  - `@MainActor final class SearchModel: ObservableObject` — `query: String`, `rows: [ItemRow]`, `selection: Int`, `detail: ItemDetail?`, `revealed: [FieldKey: String]`, `state: PanelState`.
  - `enum PanelState { noAccounts, allLocked([AccountView]), ready }`
  - Arama her `query` değişikliğinde senkron çalışır, limit 50. Gecikme (debounce) yok.
  - Boş sorgu: çekirdeğin boş sorgu sırası (sık ve son kullanılanlar).
  - Klavye: `↑`/`↓` seçim, `Enter` varsayılan eylem (Login: şifreyi kopyala, Kart: numarayı kopyala, diğerleri: detayı odakla), `⌘C` şifre veya ana gizli alan kopyala, `⇧⌘C` kullanıcı adı kopyala, `⌥⌘C` TOTP kodu kopyala, `⌘L` büyük yazı, `⌘O` URL aç, `⌘R` seçili alanı göster/gizle, `→` detaya geç, `←` listeye dön, `Esc` kapat. Eylemler Task 8'de bağlanır. Bu görev yalnızca seçim, detay ve ipucu çubuğunu yapar.
  - Satır: tür simgesi (SF Symbols), ad, alt başlık, birden fazla hesap varsa hesap etiketi, TOTP ve reprompt göstergesi.
  - Detay: alanlar `FieldView` sırası ile. Gizli alanlar `••••••••` olarak gelir. `view_password == false` ise şifre satırı "Hidden by your organization" yazar ve kopyalama kapalıdır.
  - Seçim değişince `revealed` boşaltılır.

- [ ] **Step 1: Başarısız testleri yaz** (sahte `VaultAPI`)

`testTypingUpdatesRows`, `testArrowKeysMoveSelectionAndClamp`, `testSelectionLoadsDetail`, `testSelectionChangeClearsRevealed`, `testNoAccountsState`, `testAllLockedShowsUnlockRow` (Enter → `onUnlockRequested` çağrılır), `testOneLockedOneOpenShowsRowsAndLockedHint`, `testHiddenPasswordIsNotCopyable`, `testMultipleAccountsShowAccountLabel`.

- [ ] **Step 2:** `APP_TEST -only-testing:QuickVaultTests/SearchModelTests` → FAIL.
- [ ] **Step 3: Uygula.**
- [ ] **Step 4:** `APP_TEST` → PASS.
- [ ] **Step 5: Commit** — `feat(app): search list, item detail and keyboard navigation`

---

### Task 8: Eylemler: kopyalama, gösterme, TOTP, büyük yazı, URL, reprompt

**Files:**
- Create: `app/QuickVault/Actions/Clipboard.swift`, `Actions/LargeTypeWindow.swift`, `Actions/ItemActions.swift`, `Actions/RepromptPrompt.swift`
- Modify: `Panel/SearchModel.swift`, `Panel/DetailView.swift`
- Test: `app/QuickVaultTests/ClipboardTests.swift`, `ItemActionsTests.swift`

**Interfaces:**
- Produces:
  - `@MainActor final class Clipboard` — `init(pasteboard: NSPasteboard, clock: any ClockProtocol)`. `copy(_ value: String, clearAfter: Duration)`: değeri `.string` olarak, ayrıca `org.nspasteboard.ConcealedType` tipini boş veri ile yazar. `changeCount` değerini saklar. Süre dolunca `changeCount` aynıysa panoyu temizler, değilse dokunmaz. Uygulama kapanırken bekleyen temizleme hemen yapılır.
  - `@MainActor final class ItemActions` — `copy(field:)`, `toggleReveal(field:)`, `showLargeType(field:)`, `openURL(index:)`, `copyTOTP()`. Hepsi:
    1. `vault.reveal(item, field, purpose)` çağırır (`Copy`, `Display`).
    2. `RepromptRequired` gelirse `RepromptPrompt` açar (Touch ID açıksa önce Touch ID, sonra ana şifre). Başarılıysa çağrıyı bir kez tekrarlar.
    3. `PasswordHidden` gelirse işlem yapmaz ve "Hidden by your organization" gösterir.
    4. Başarılı kopyalama ve URL açmadan sonra `vault.recordUse(item)` çağırır.
    5. Kopyalamadan sonra paneli kapatır ve kısa bir "Copied" bildirimi gösterir (panel içinde, 1 saniye).
  - `LargeTypeWindow` — değeri ekranın ortasında büyük, eşit genişlikli yazı ile gösterir. Rakamlar ve harfler farklı renktedir. Her 4 karakterde bir boşluk. `Esc` veya tıklama kapatır. Pencere kapanınca değer bellekten atılır.
  - TOTP: detayda kod ve geri sayım (saniyede bir `vault.totp` çağrısı, yalnızca detay görünürken).
  - URL açma: `NSWorkspace.shared.open`. Yalnızca `http` ve `https` adresleri açılır. Şeması olmayan adrese `https://` eklenir.

- [ ] **Step 1: Başarısız testleri yaz**

`ClipboardTests` (geçici adlı `NSPasteboard`, sahte saat): `testCopyMarksConcealed`, `testClearAfterTimeout`, `testClearKeepsForeignContent`, `testPendingClearRunsOnQuit`. `ItemActionsTests` (sahte `VaultAPI`): `testRepromptThenRetrySucceeds`, `testRepromptCancelDoesNothing`, `testHiddenPasswordShowsMessage`, `testCopyRecordsUse`, `testOpenURLRejectsJavascriptScheme`, `testOpenURLAddsHttps`, `testLargeTypeGroupsByFour`.

- [ ] **Step 2:** `APP_TEST` → FAIL.
- [ ] **Step 3: Uygula.**
- [ ] **Step 4:** `APP_TEST` → PASS.
- [ ] **Step 5: Commit** — `feat(app): copy, reveal, TOTP, large type, open URL and reprompt`

---

### Task 9: Touch ID (Secure Enclave)

**Files:**
- Create: `app/QuickVault/Biometrics/BiometricUnlock.swift`, `Biometrics/SecureEnclaveBox.swift`
- Test: `app/QuickVaultTests/BiometricUnlockTests.swift`

**Interfaces:**
- Produces:
  - `protocol KeyBox` — `seal(_ data: Data) throws -> SealedKey`, `open(_ sealed: SealedKey, reason: String) async throws -> Data`. `SecureEnclaveBox` gerçek uygulamadır. Testler `FakeKeyBox` kullanır.
  - `SecureEnclaveBox`: `SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl:)` ile anahtar oluşturur. Erişim kuralı `[.privateKeyUsage, .biometryCurrentSet]`. Mühürleme: geçici P-256 anahtarı ile anahtar anlaşması, HKDF-SHA256 (bilgi metni `"QuickVault Touch ID v1"`), AES-GCM. İlişkili veri: hesap kimliği ve oluşturma zamanı.
  - `@MainActor final class BiometricUnlock` — hesap başına `SealedKey` ve oluşturma zamanı **yalnızca bellekte** tutulur (benim kararım, aşağıda). `enroll(account:)` ana şifre ile açılıştan sonra `vault.exportUserKey` alır, mühürler, ham baytları sıfırlar. `unlock(account:)` açar ve `vault.unlockUserKey` çağırır. `verify(account:)` reprompt için `vault.verifyUserKey` çağırır.
  - Süre: oluşturmadan 14 gün sonra kayıt silinir, ana şifre istenir. Biyometri değişince (`biometryCurrentSet`) açma başarısız olur, kayıt silinir, ana şifre istenir. Uygulama kapanınca bellek gider. Bu yüzden ilk açılış her zaman ana şifre ister.
  - Karar notu: spec "şifreli dosyaya yazılır" der. Uygulama kapanınca ve Mac yeniden başlayınca dosya zaten silinecekti. Bellekte tutmak aynı davranışı verir ve diske hiçbir şey yazmaz. Bu karar ledger'a yazılır.
  - Ayarlarda Touch ID kapalıysa kayıt yapılmaz ve mevcut kayıtlar silinir.

- [ ] **Step 1: Uygunluk kontrolü.** Ad-hoc imzalı bir derlemede `SecureEnclave.isAvailable` ve anahtar oluşturma çalışmalı. Küçük bir test hedefi veya `swift` betiği ile dene. Çalışmazsa dur ve sonucu ledger'a yaz (bu, planı bozan bir durumdur).
- [ ] **Step 2: Başarısız testleri yaz** (`FakeKeyBox`, sahte saat)

`testEnrollThenUnlock`, `testExpiresAfter14Days`, `testOpenFailureDeletesEntryAndAsksPassword`, `testDisabledSettingRemovesEntries`, `testRawKeyBytesAreZeroedAfterSeal` (sahte kutu aldığı `Data` kopyasını tutmaz, `BiometricUnlock` yerel tamponu sıfırlar), `testRepromptUsesVerifyUserKey`.

- [ ] **Step 3:** `APP_TEST` → FAIL.
- [ ] **Step 4: Uygula.**
- [ ] **Step 5:** `APP_TEST` → PASS.
- [ ] **Step 6: Commit** — `feat(app): Touch ID unlock with a Secure Enclave key`

---

### Task 10: Giriş, kilit açma, kilit olayları ve senkronizasyon

**Files:**
- Create: `app/QuickVault/Accounts/LoginModel.swift`, `Accounts/LoginWindow.swift`, `Accounts/UnlockModel.swift`, `Accounts/UnlockWindow.swift`, `Lifecycle/LockMonitor.swift`, `Lifecycle/SyncScheduler.swift`
- Test: `app/QuickVaultTests/LoginModelTests.swift`, `UnlockModelTests.swift`, `LockMonitorTests.swift`, `SyncSchedulerTests.swift`

**Interfaces:**
- Consumes: `Login` (Task 4), `VaultAPI`, `BiometricUnlock`, `AppState`, `SearchModel`
- Produces:
  - `LoginModel` — adım makinesi: `server` (US / EU / self-hosted adres) → `method` (e-posta ve şifre / API anahtarı / SSO) → `LoginStep` adımları. 2FA ekranı: sağlayıcı seçimi, kod alanı, e-posta için "Send code again", Duo ve WebAuthn için "Open in browser" düğmesi ve "Paste the address" alanı, self-hosted WebAuthn için açık onay kutusu (Plan 1 kuralı). Yeni cihaz kodu alanı. API anahtarı ve SSO sonrası ana şifre alanı. Hata metinleri `VaultError` değerine göre sabit metinlerdir.
  - `UnlockModel` — hesap seçimi, ana şifre alanı, Touch ID düğmesi (kayıt varsa). Ana şifre ile açılınca Touch ID açıksa `enroll` çağrılır. `SessionExpired` gelirse yeniden giriş ekranı açılır (`resume_session`). `KeyRotated` gelirse mesaj ve "Remove and add again" düğmesi.
  - `LockMonitor` — şu olaylarda `vault.lockAll()`, `SearchModel` temizliği ve Touch ID dışında bekleyen değerlerin silinmesi: `NSWorkspace.willSleepNotification`, `com.apple.screenIsLocked` (dağıtık bildirim), `NSWorkspace.sessionDidResignActiveNotification`, menüden "Lock All". Her 30 saniyede `vault.tick()`. `log_out` dönen hesap için oturum bilgisi silinir ve sonraki açılış yeniden giriş ister.
  - `SyncScheduler` — kilit açılınca hemen, sonra her 5 dakikada bir, menüden elle. Aynı hesap için aynı anda tek senkronizasyon. Hata kasayı açık bırakır, `AppState.syncStatus` alanına yazılır. `SessionExpired` menüde "Sign in again" gösterir. `KeyRotated` kasayı açık bırakır ve uyarı gösterir. Beklenmeyen bir hata (`Other`) hesabı kilitler (spec 9).
  - Uygulama açılışında ve ilk hesap yokken giriş penceresi açılır. Kilitli hesap varken kısayol paneli açar ve panel kilit açma satırını gösterir.

- [ ] **Step 1: Başarısız testleri yaz** (sahte `VaultAPI`, sahte `Login`, sahte saat, sahte bildirim merkezi)

`LoginModelTests`: `testPasswordLoginHappyPath`, `testTwoFactorStepShowsProviders`, `testEmailResendCallsSendCode`, `testDuoPasteSubmitsResult`, `testSelfHostedWebAuthnNeedsConsent`, `testNewDeviceCodeStep`, `testApiKeyAsksMasterPassword`, `testInsecureServerUrlShowsError`, `testAccountExistsShowsError`.
`UnlockModelTests`: `testWrongPasswordShowsError`, `testUnlockEnrollsTouchIDWhenEnabled`, `testSessionExpiredOpensRelogin`, `testKeyRotatedOffersRemove`.
`LockMonitorTests`: `testSleepLocksAll`, `testScreenLockLocksAll`, `testSessionResignLocksAll`, `testTickLocksExpired`, `testLockClearsRevealedValues` (detayda gösterilen şifre silinir, `SearchModel.state` kilitli duruma geçer), `testLogOutActionForgetsSession`.
`SyncSchedulerTests`: `testSyncOnUnlock`, `testSyncEveryFiveMinutes`, `testNoParallelSyncForSameAccount`, `testSyncFailureKeepsVaultOpen`, `testUnexpectedErrorLocksAccount`.

- [ ] **Step 2:** `APP_TEST` → FAIL.
- [ ] **Step 3: Uygula.**
- [ ] **Step 4:** `APP_TEST` → PASS.
- [ ] **Step 5: Commit** — `feat(app): login, unlock, lock events and background sync`

---

### Task 11: Ayarlar penceresi

**Files:**
- Create: `app/QuickVault/Settings/SettingsWindow.swift`, `Settings/SettingsModel.swift`
- Test: `app/QuickVaultTests/SettingsModelTests.swift`

**Interfaces:**
- Produces: sekmeler "General", "Security", "Accounts".
  - General: kısayol kaydedici (Task 6), "Start at login" (`SMAppService.mainApp`), dil sistemden gelir.
  - Security: kilit zaman aşımı seçenekleri 1, 5, 15, 30, 60, 240 dakika ve "Never" yok (en uzun 240, benim kararım). Seçim `vault.setTimeoutMinutes` çağırır. Politika daha kısa bir süre koyduysa altında "Your organization limits this to N minutes" yazar. Pano temizleme 30, 60, 90, 120, 300 saniye. Touch ID açma ve kapama (cihazda yoksa kapalı ve açıklama metni).
  - Accounts: hesap listesi, "Add Account…", seçili hesap için "Lock", "Sync Now", "Remove…" (onay ister: "This removes the account from this Mac. The vault on the server does not change.").

- [ ] **Step 1: Başarısız testleri yaz**

`testTimeoutChangeCallsVault`, `testPolicyLimitIsShown`, `testRemoveNeedsConfirmation`, `testTouchIDToggleOffClearsEntries`, `testHotkeyChangeFailureRestoresOld`.

- [ ] **Step 2:** `APP_TEST` → FAIL.
- [ ] **Step 3: Uygula.** Bütün metinler `Localizable.xcstrings` içinde, İngilizce ve Türkçe.
- [ ] **Step 4:** `APP_TEST` → PASS.
- [ ] **Step 5: Commit** — `feat(app): settings window`

---

### Task 12: Uygulama denemesi (kullanıcı ile)

**Files:**
- Create: `docs/trials/2026-12-app-trial.md`

- [ ] **Step 1:** Controller şunları yapar: `scripts/build-core.sh release`, `cd app && xcodegen generate && xcodebuild -configuration Release build`, uygulamayı `build/` altına kopyalar. Tüm Rust ve Swift testleri geçer.
- [ ] **Step 2:** Kullanıcı uygulamayı açar ve gerçek hesabı ile giriş yapar. Şifreyi ve 2FA kodunu kullanıcı girer.
- [ ] **Step 3:** Kullanıcı şu listeyi dener. Controller her madde için geçti veya kaldı yazar.
  1. Kısayol paneli açar, `Esc` ve dışarı tıklama kapatır.
  2. Arama doğru öğeleri bulur. Ok tuşları ve `Enter` çalışır.
  3. Şifre, kullanıcı adı ve TOTP kopyalanır. Pano 90 saniye sonra temizlenir.
  4. Büyük yazı ve URL açma çalışır.
  5. Reprompt işaretli bir öğe şifre veya Touch ID ister.
  6. Kilitle, Touch ID ile aç. Mac uykuya geçince kasa kilitlenir.
  7. Menü çubuğu kilit durumunu doğru gösterir.
  8. Ayarlar: kısayol değişir, zaman aşımı değişir.
- [ ] **Step 4: Ölçümler.** `os_signpost` (`PanelShow`) ile kısayoldan panele süre, Activity Monitor ile boşta bellek ve CPU (5 dakika boşta), Touch ID açma süresi (`BiometricUnlock` signpost, sistem ekranı hariç).
- [ ] **Step 5:** Sonuçlar rapora yalnızca sayı ve geçti/kaldı olarak yazılır. Öğe adı ve e-posta yazılmaz.
- [ ] **Step 6: Commit** — `docs: app trial report`
