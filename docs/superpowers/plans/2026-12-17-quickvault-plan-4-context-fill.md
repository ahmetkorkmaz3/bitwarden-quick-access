# QuickVault Plan 4: bağlama göre öneri ve doldurma

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Panel öne çıkan uygulamaya veya tarayıcı sekmesine uyan login öğelerini en üstte gösterir. Seçilen login öğesi o uygulamaya güvenli bir şekilde doldurulur (spec özellik 4 ve 5).

**Architecture:** Çekirdek (`SearchIndex::context_set`) bağlam eşleştirmesini zaten yapar. Bu plan onu FFI ile Swift'e açar ve bir sayfa kontrolü (`page_matches`) ekler. Swift tarafında yeni `Fill/` klasörü bağlamı okur (NSWorkspace, AppleScript, Accessibility), doldurma adımlarını saf bir fonksiyonla planlar ve adımları Accessibility API veya `CGEvent` ile çalıştırır. Plan 3'ün açık konuları (M-2, `afterUnlock`, M-5, ölçümler) de bu planda kapanır.

**Tech Stack:** Rust 2021, `uniffi` 0.33, Swift 6.4, Xcode 27, XcodeGen, SwiftUI, AppKit, ApplicationServices (`AXUIElement`), CoreGraphics (`CGEvent`), Carbon (`IsSecureEventInputEnabled`), `NSAppleScript`, `os.Logger`, XCTest.

**Spec:** `docs/superpowers/specs/2026-12-16-bitwarden-quick-access-design.md` (özellikler 4 ve 5, bölüm 7.3, 7.4, 8, 9)
**Önceki plan:** `docs/superpowers/plans/2026-12-17-quickvault-plan-3-app.md` (tamamlandı, açık konular `docs/superpowers/notes/2026-12-17-plan-3-carryover.md`)

## Plan dizisindeki yeri

| Plan | İçerik | Durum |
|---|---|---|
| 1 | Şifreleme, giriş, senkronizasyon, `qv-probe`, deneme | Bitti |
| 2 | Öğe modeli, URI eşleştirme, TOTP, arama, önbellek, kilit, çoklu hesap | Bitti |
| 3 | `uniffi` köprüsü ve macOS uygulaması | Bitti |
| **4 (bu plan)** | Bağlam (özellik 4), doldurma (özellik 5), Plan 3 açık konuları | Şimdi |
| 5 | Dağıtım ve CI (imza, notarize veya kendi sertifika, Sparkle, Homebrew) | Plan 4 sonrası |

## Global Constraints

- Plan 3'ün Global Constraints bölümü olduğu gibi geçerlidir (onay yok, salt okunur, diske çözülmüş veri yok, gizli değerler yalnızca kullanım anında, hata mesajında gizli değer yok, varsayılanlar, performans hedefleri, macOS 14 universal, ad-hoc imza, xcstrings İngilizce ve Türkçe, VoiceOver etiketi, commit trailer).
- **Güvenlik kontrolü 1 (spec 7.4):** Doldurmadan hemen önce öne çıkan uygulamanın `pid` değeri, panel açılırken kaydedilen `pid` ile aynı olmalı. Aynı değilse hiçbir tuş gönderilmez ve kullanıcı uyarılır.
- **Güvenlik kontrolü 2 (spec 7.4):** Hedef bir tarayıcı ise sekme URL'si doldurma anında tekrar okunur. Öğenin URI değeri bu URL ile Bitwarden kurallarına göre eşleşmezse veya URL okunamazsa uygulama onay ister. Onay ekranı sitenin host değerini gösterir (okunamazsa "bilinmeyen site").
- Odaktaki alan şifre alanı ise yalnızca şifre yazılır (spec 7.4).
- Hedef uygulama panel açılmadan önce kaydedilir. Odaktaki alan doldurma anında okunur (benim kararım: panel uygulamayı aktif yapmadığı için odak değişmez ve son değer daha doğrudur).
- `macapp://<bundle id>` Bitwarden'ın tanımladığı bir şema değildir. Bu, macOS uygulamaları için bu projenin kuralıdır. README bunu anlatır (Plan 5).
- Kullanıcı adı yoksa ve odaktaki alan şifre alanı değilse hiçbir şey yazılmaz. Panel "Önce şifre alanına tıklayın" mesajını gösterir (benim kararım: şifre görünür bir alana yazılmaz).
- Doldurma yalnızca `login` öğelerinde çalışır. Kart, kimlik ve diğer türler kopyalama ile çalışır (spec 2.5).
- Apple Events yalnızca listedeki tarayıcılara gider ve yalnızca aktif sekmenin URL'sini okur. Başka komut gönderilmez.
- Doldurma için okunan değerler `reveal(..., purpose: .fill)` ile alınır, tuş gönderiminden hemen sonra bırakılır. URL'ler ve öğe verisi log'a yazılmaz. Performans log'u yalnızca ölçüm adını ve milisaniyeyi yazar.
- Uygulama macOS izinlerini kendisi açmaz. Accessibility izni yoksa sistem istem ekranını bir kez gösterir ve Sistem Ayarları'nı açan bir düğme sunar.

## Review Focus

1. **Panel açıkken kullanıcı başka bir uygulamaya geçer, sonra `Enter` basar (veya bir uyarı penceresi odağı alır):** Beklenen: hiçbir tuş gönderilmez, "Doldurma durdu: uygulama değişti" mesajı görünür. Test: Task 5, `testFillStopsWhenFrontmostAppChanged`.
2. **Panel açıldıktan sonra tarayıcı sekmesi başka bir siteye geçer:** Beklenen: URL doldurma anında tekrar okunur, eşleşme yoksa yeni sitenin host değeri ile onay istenir. Test: Task 5, `testFillAsksWhenPageChanged`.
3. **Odaktaki alan şifre alanıdır:** Beklenen: yalnızca şifre yazılır, `Tab` gönderilmez. Test: Task 4, `testSecureFieldGetsPasswordOnly`.
4. **Accessibility izni yok:** Beklenen: hiçbir tuş gönderilmez, panel açık kalır, mesaj ve "Sistem Ayarları'nı aç" düğmesi görünür. Kopyalama çalışmaya devam eder. Test: Task 5, `testFillWithoutPermissionShowsNotice`.
5. **Güvenli klavye girişi açık (örnek: Terminal "Secure Keyboard Entry"):** Beklenen: ilk tuştan önce durur, yarım doldurma yok, mesaj görünür. Test: Task 4, `testSecureInputStopsBeforeTyping`.

---

## Dosya yapısı

```
crates/quickvault-core/src/
  vault/search.rs           (değişir) bundle id ile uygulama eşleştirme
  account/manager.rs        (değişir) page_matches, sync_apply ölçümü
crates/quickvault-ffi/src/
  types.rs                  (değişir) SearchContext, PageMatch, ItemRow.context_match
  vault.rs                  (değişir) search(context), page_matches, try_search
app/QuickVault/
  Fill/FillTarget.swift     (yeni) hedef uygulama, tarayıcı türü
  Fill/ContextReader.swift  (yeni) öne çıkan uygulama ve sekme URL'si
  Fill/FillPlan.swift       (yeni) doldurma adımları (saf mantık)
  Fill/FillDriver.swift     (yeni) Accessibility ve CGEvent ile yazma
  Fill/AccessibilityPermission.swift (yeni)
  Fill/FillController.swift (yeni) kontroller, onay, akış
  Fill/FillConfirmPrompt.swift (yeni) site onay ekranı
  App/Perf.swift            (yeni) performans log'u
  Info.plist                (değişir) NSAppleEventsUsageDescription
  InfoPlist.xcstrings       (yeni) izin metni, İngilizce ve Türkçe
docs/trials/2026-12-fill-trial.md (Task 7)
```

## Ortak komutlar

- `CORE_TEST`: `QV_VAULTWARDEN_URL=http://127.0.0.1:8099 cargo test --workspace --release` ve `cargo clippy --workspace --all-targets -- -D warnings`. Vaultwarden çalışmıyorsa önce `scripts/vaultwarden-up.sh`.
- `APP_TEST`: `cd app && xcodegen generate && xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -destination 'platform=macOS' test`. Belirli bir test: `APP_TEST -only-testing:QuickVaultTests/<Sınıf>/<test>`.
- Release: `xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -configuration Release -destination 'generic/platform=macOS' -derivedDataPath ../build/dd build` (R10).
- FFI değişince `scripts/build-core.sh release` Swift bağlamasını yeniden üretir. Xcode'daki `RustCore` hedefi bunu kendisi çalıştırır.

---

### Task 1: Bağlam araması ve sayfa kontrolü (Rust ve FFI)

**Files:**
- Modify: `crates/quickvault-core/src/vault/search.rs` (`context_set`)
- Modify: `crates/quickvault-core/src/account/manager.rs`
- Modify: `crates/quickvault-ffi/src/types.rs`, `crates/quickvault-ffi/src/vault.rs`
- Modify: `app/QuickVault/Core/VaultAPI.swift`, `app/QuickVault/Core/VaultService.swift`, `app/QuickVault/Panel/SearchModel.swift` (iki çağrı, `context: nil`), `app/QuickVaultTests/FakeVault.swift`

**Interfaces:**
- Consumes: `SearchIndex::search(query, ctx: Option<&Context>, ...)`, `uri_matches(item_uri, match_type, default, page)`.
- Produces:
  - core: `pub enum PageMatch { Matches, NoMatch, NoUris, BadUrl }` ve `AccountManager::page_matches(&self, id: ItemId, page_url: &str) -> Result<PageMatch>`.
  - ffi: `#[derive(uniffi::Record)] pub struct SearchContext { pub url: Option<String>, pub app_bundle_id: Option<String>, pub app_name: Option<String> }`, `#[derive(uniffi::Enum)] pub enum PageMatch { Matches, NoMatch, NoUris, BadUrl }`, `ItemRow.context_match: bool`.
  - ffi: `Vault::search(&self, query: String, context: Option<SearchContext>, limit: u32) -> Vec<ItemRow>` ve `Vault::page_matches(&self, item: ItemRef, page_url: String) -> Result<PageMatch, VaultError>`.
  - Swift: `func search(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow]` ve `func pageMatches(_ ref: ItemRef, pageURL: String) throws(UserFacingError) -> PageMatch`.

- [ ] **Step 1: Core testlerini yaz** (`search.rs` ve `manager.rs` test modülleri)
  - `context_bundle_id_matches_app_uri`: URI'si `macapp://com.example.mail` olan öğe ve URI'si `com.example.mail` olan öğe, `Context { app_bundle_id: Some("com.example.mail"), .. }` ile `context_match == true` verir. URI'si `https://mail.example.com` olan öğe vermez. Karşılaştırma büyük ve küçük harfe duyarsızdır.
  - `context_url_wins_over_app`: `url` ve `app_bundle_id` birlikte verilirse yalnızca URL kuralı çalışır (bugünkü davranış).
  - `page_matches_domain`: URI `https://accounts.example.com/login`, sayfa `https://www.example.com/x` → `Matches`. Sayfa `https://example.org` → `NoMatch`.
  - `page_matches_never_and_no_uris`: yalnızca `Never` tipli URI'si olan öğe → `NoMatch`. URI'si olmayan öğe → `NoUris`. Sayfa `not a url` → `BadUrl`. Sayfada kullanıcı bilgisi (`https://u:p@example.com`) → `NoMatch`.
  - `page_matches_locked_account`: kilitli hesabın öğesi → `Err(Locked)`.
- [ ] **Step 2:** `CORE_TEST` çalıştır. Yeni testler derlenmez veya başarısız olur.
- [ ] **Step 3:** `context_set` içinde `ctx.url` yoksa ve `app_bundle_id` varsa: öğenin her login URI'si için baştaki `macapp://` veya `iosapp://` silinir, boşluklar kırpılır, sonuç bundle id ile harf duyarsız karşılaştırılır. Bu küme `app_name` kümesi ile birleşir. Bundle id eşleşmesi için dizinde `bundle_map: HashMap<String, Vec<u32>>` kurulur (`domain_map` ile aynı yerde, `build` ve `replace_account` sırasında).
- [ ] **Step 4:** `page_matches` öğenin login URI'lerini `uri_matches(uri, match_type, UriMatchType::Domain, &page)` ile dener. Varsayılan eşleştirme `Domain`'dir (`context_set` ile aynı). İlk eşleşme `Matches` döndürür.
- [ ] **Step 5:** FFI türlerini ve metodlarını ekle. `search` içinde geçersiz bir `url` metni hata vermez, `url: None` gibi davranır. `ItemRow.context_match` `SearchHit.context_match` değerinden gelir.
- [ ] **Step 6:** Swift tarafını yeni imzaya geçir. `SearchModel` şimdilik `context: nil` gönderir. `FakeVault.search` bir `contextMatches: Set<String>` (öğe kimliği) alır ve bu öğeleri `context_match: true` ile başa koyar. `FakeVault.pageMatchResult: PageMatch` eklenir.
- [ ] **Step 7:** `CORE_TEST` ve `APP_TEST` geçer.
- [ ] **Step 8:** Commit: `feat(core,ffi): expose context search and the page check`

### Task 2: Senkronizasyon sırasında yazma takılması (M-5)

**Files:**
- Modify: `crates/quickvault-core/src/account/manager.rs` (test), `crates/quickvault-ffi/src/vault.rs`
- Modify: `app/QuickVault/Core/VaultAPI.swift`, `VaultService.swift`, `app/QuickVault/Panel/SearchModel.swift`, `FakeVault.swift`

**Interfaces:**
- Produces (yalnızca Step 3 kuralı uygulanırsa): ffi `Vault::try_search(&self, query: String, context: Option<SearchContext>, limit: u32) -> Option<Vec<ItemRow>>`. `None`: yönetici kilidi başka bir iş tarafından tutuluyor. Swift: `func trySearch(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow]?`.

- [ ] **Step 1:** `#[ignore]` işaretli bir ölçüm testi yaz: `sync_apply_hold_time_10k`. 10.000 sentetik login öğesi ile bir `SyncDone` hazırlar ve `sync_apply` süresini `Instant` ile ölçer, `eprintln!` ile yazar. Çalıştır: `cargo test --release -p quickvault-core sync_apply_hold_time_10k -- --ignored --nocapture`. Süreyi ledger'a yaz.
- [ ] **Step 2:** Süre 16 ms veya altında ise: kural "değişiklik yok". Ledger'a yaz ve Step 5'e geç.
- [ ] **Step 3:** Süre 16 ms üstünde ise: FFI `try_search` ekle. Yönetici kilidini `Mutex::try_lock` ile alır. `SearchModel` her tuş vuruşunda `trySearch` çağırır. `nil` gelirse eski satırlar kalır ve `pendingSearch = true` olur. `vaultDidChange()` (senkronizasyon bitince zaten çağrılır) bekleyen aramayı tekrar çalıştırır.
- [ ] **Step 4:** Test `testBusyVaultKeepsRowsAndRetries`: `FakeVault.busy = true` iken sorgu değişir → satırlar değişmez. `busy = false` ve `vaultDidChange()` → yeni sorgunun satırları görünür.
- [ ] **Step 5:** `CORE_TEST` ve `APP_TEST` geçer. Commit: `perf: keep typing responsive during a sync apply` (Step 2 kuralında yalnızca test ve ledger notu: `test(core): measure the sync apply hold time`).

### Task 3: Bağlamı okuma ve önerileri gösterme

**Files:**
- Create: `app/QuickVault/Fill/FillTarget.swift`, `app/QuickVault/Fill/ContextReader.swift`, `app/QuickVault/InfoPlist.xcstrings`
- Modify: `app/QuickVault/Info.plist`, `app/QuickVault/Panel/PanelController.swift`, `SearchModel.swift`, `ResultRowView.swift`, `Localizable.xcstrings`
- Test: `app/QuickVaultTests/FillTargetTests.swift`, `SearchModelTests.swift`, `PanelControllerTests.swift`

**Interfaces:**
- Consumes: Task 1 `search(query:context:limit:)`, `ItemRow.contextMatch`.
- Produces:
  - `enum Browser: Equatable, Sendable { case safari, chromium, firefox; static func kind(bundleId: String) -> Browser? }`
  - `struct FillTarget: Equatable, Sendable { let pid: pid_t; let bundleId: String?; let appName: String?; let browser: Browser? }`
  - `@MainActor protocol ContextReading { func frontmostTarget() -> FillTarget?; func pageURL(for target: FillTarget) async -> URL? }` ve gerçek `SystemContextReader`.
  - `SearchModel.panelDidShow(target: FillTarget?)` (eski `panelDidShow()` yerine), `SearchModel.target: FillTarget?`.

- [ ] **Step 1: Testleri yaz**
  - `testBrowserKinds`: `com.apple.Safari` ve `com.apple.SafariTechnologyPreview` → `.safari`. `com.google.Chrome`, `com.google.Chrome.canary`, `com.microsoft.edgemac`, `com.brave.Browser`, `company.thebrowser.Browser`, `com.vivaldi.Vivaldi` → `.chromium`. `org.mozilla.firefox` → `.firefox`. `com.apple.mail` → `nil`.
  - `testShowPassesAppContextFirst`: sahte okuyucu hedef `com.example.mail` verir → ilk arama `SearchContext(url: nil, appBundleId: "com.example.mail", appName: ...)` ile yapılır.
  - `testPageURLReordersWhenUntouched`: sorgu boş, seçim 0 ve kullanıcı ok tuşuna basmadı → URL gelince arama `url` ile tekrar çalışır.
  - `testPageURLDoesNotMoveUserSelection`: kullanıcı yazdı veya seçimi değiştirdi → URL gelince yalnızca `target` güncellenir, satırlar değişmez.
  - `testOwnAppIsNoTarget`: öne çıkan uygulama QuickVault ise `frontmostTarget()` `nil` verir ve arama `context: nil` ile yapılır.
- [ ] **Step 2:** `APP_TEST` çalıştır. Testler başarısız olur.
- [ ] **Step 3:** `SystemContextReader.frontmostTarget()` `NSWorkspace.shared.frontmostApplication` okur. Senkron ve kısadır (50 ms panel bütçesi). `pageURL(for:)`:
  - Safari: `tell application id "<bundleId>" to return URL of front document`.
  - Chromium ailesi: `tell application id "<bundleId>" to return URL of active tab of front window`.
  - Firefox: Accessibility ile odaktaki pencerenin araç çubuğundaki ilk `AXTextField` değeri. Şeması yoksa başına `https://` eklenir.
  - AppleScript tek bir seri `DispatchQueue` üzerinde `NSAppleScript` ile çalışır. 500 ms sonra veya herhangi bir hatada sonuç `nil` olur. Sonuç `http` veya `https` değilse `nil`.
- [ ] **Step 4:** `PanelController.show()` hedefi `makeKeyAndOrderFront` çağrısından önce alır ve `content.panelDidShow(target:)` ile verir. Tarayıcı ise `pageURL` bir `Task` içinde okunur. Panel bu sonucu beklemez.
- [ ] **Step 5:** `ResultRowView` `contextMatch` satırlarında küçük bir "Suggested" etiketi gösterir (TR "Önerilen", VoiceOver etiketi de aynı).
- [ ] **Step 6:** `Info.plist` içine `NSAppleEventsUsageDescription` ekle: "QuickVault reads the address of the active tab to suggest and fill the matching login." TR (`InfoPlist.xcstrings`): "QuickVault, eşleşen login öğesini önermek ve doldurmak için aktif sekmenin adresini okur."
- [ ] **Step 7:** `APP_TEST` geçer. Commit: `feat(app): suggest logins for the front app and tab`

### Task 4: Doldurma adımları ve sürücü

**Files:**
- Create: `app/QuickVault/Fill/FillPlan.swift`, `FillDriver.swift`, `AccessibilityPermission.swift`
- Test: `app/QuickVaultTests/FillPlanTests.swift`, `app/QuickVaultTests/FakeFillDriver.swift`

**Interfaces:**
- Produces:
  - `enum FillMode: Equatable, Sendable { case login, loginAndSubmit, totp }`
  - `enum FocusedField: Equatable, Sendable { case secure, text, unknown }`
  - `enum FillKey: Equatable, Sendable { case tab, returnKey }`
  - `enum FillStep: Equatable, Sendable { case text(FieldKey), key(FillKey) }`
  - `enum FillPlan { static func steps(mode: FillMode, focused: FocusedField, hasUsername: Bool) -> [FillStep]? }` (`nil`: hiçbir şey yazılmaz).
  - `enum FillError: Error, Equatable { case notTrusted, secureInput, targetChanged, needsPasswordField, typingFailed }`. Her birinin `Localizable.xcstrings` içinde sabit mesajı vardır.
  - `@MainActor protocol FillDriving { func focusedField(pid: pid_t) -> FocusedField; func setFocusedValue(_ text: String, pid: pid_t) -> Bool; func type(_ text: String) throws(FillError); func press(_ key: FillKey) throws(FillError); var secureInputOn: Bool { get } }`
  - `@MainActor protocol AccessibilityChecking { var isTrusted: Bool { get }; func requestPrompt(); func openSettings() }`
  - `@MainActor func runFill(steps: [FillStep], values: [FieldKey: String], pid: pid_t, browser: Bool, driver: any FillDriving) throws(FillError)`

- [ ] **Step 1: Testleri yaz** (`FillPlanTests`, sahte sürücü çağrıları sırasıyla kaydeder)
  - `testLoginFillsUsernameTabPassword`: `.login`, `.text`, `hasUsername: true` → `[.text(.username), .key(.tab), .text(.password)]`. `.unknown` aynı sonucu verir.
  - `testSecureFieldGetsPasswordOnly`: `.login`, `.secure` → `[.text(.password)]`. `.loginAndSubmit`, `.secure` → `[.text(.password), .key(.returnKey)]`.
  - `testNoUsernameNeedsPasswordField`: `hasUsername: false`, `.text` → `nil`. `hasUsername: false`, `.secure` → `[.text(.password)]`.
  - `testSubmitAddsReturn`: `.loginAndSubmit`, `.text` → son adım `.key(.returnKey)`.
  - `testTotpMode`: `.totp` → `[.text(.totp)]`, odaktaki alandan bağımsız.
  - `testSecureInputStopsBeforeTyping`: `secureInputOn == true` → `runFill` `.secureInput` atar ve sürücüde hiçbir `type` veya `press` çağrısı yoktur.
  - `testBrowserAlwaysTypes`: `browser: true` → metin adımları `type` ile yazılır, `setFocusedValue` çağrılmaz.
  - `testNativeTriesAccessibilityFirst`: `browser: false`, `setFocusedValue` `true` döner → `type` çağrılmaz. `false` döner → `type` çağrılır.
- [ ] **Step 2:** `APP_TEST` çalıştır. Testler başarısız olur.
- [ ] **Step 3:** `FillPlan.steps` ve `runFill` yaz. `runFill` ilk adımdan önce `secureInputOn` değerine bakar. Bir adım hata verirse sonraki adımlar çalışmaz.
- [ ] **Step 4:** `SystemFillDriver` yaz:
  - `focusedField`: `AXUIElementCreateApplication(pid)` ve `kAXFocusedUIElementAttribute`. Alt rol `AXSecureTextField` → `.secure`. Rol `AXTextField`, `AXTextArea` veya `AXComboBox` → `.text`. Diğer durumlar ve hatalar → `.unknown`.
  - `setFocusedValue`: odaktaki öğeye `kAXValueAttribute` yazar. Sonuç `.success` değilse `false`. Güvenli olmayan alanda değeri tekrar okur, değer farklıysa `false`.
  - `type`: `CGEvent(keyboardEventSource:virtualKey:0,keyDown:)` ve `keyboardSetUnicodeString`. Metin 20 UTF-16 birimlik parçalarla gönderilir, her parça keyDown ve keyUp. `.cghidEventTap` ile gönderilir. Böylece Türkçe klavye düzeni sorun olmaz.
  - `press`: `Tab` sanal tuş 48, `Return` sanal tuş 36.
  - `secureInputOn`: `IsSecureEventInputEnabled()`.
- [ ] **Step 5:** `SystemAccessibility` yaz: `AXIsProcessTrusted()`, istem için `AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt: true])`, ayarlar için `x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility`.
- [ ] **Step 6:** `APP_TEST` geçer. Commit: `feat(app): plan and type a fill`

### Task 5: Doldurma akışı, güvenlik kontrolleri ve kısayollar

**Files:**
- Create: `app/QuickVault/Fill/FillController.swift`, `app/QuickVault/Fill/FillConfirmPrompt.swift`
- Modify: `app/QuickVault/Panel/SearchModel.swift`, `FooterHintsView.swift`, `SearchPanel.swift` (tuşlar), `app/QuickVault/Actions/ItemActions.swift` (`withReprompt` modül içi erişilebilir olur), `app/QuickVault/App/Settings.swift`, `app/QuickVault/Settings/SettingsWindow.swift`, `SettingsModel.swift`, `AppDelegate.swift` (bağlantılar), `Localizable.xcstrings`
- Test: `app/QuickVaultTests/FillControllerTests.swift`, `SearchModelTests.swift`, `SettingsTests.swift`

**Interfaces:**
- Consumes: Task 1 `pageMatches`, Task 3 `FillTarget`, `ContextReading`, Task 4 `FillPlan`, `runFill`, `FillDriving`, `AccessibilityChecking`, Plan 3 `ItemActions.withReprompt`, `Clipboard`.
- Produces:
  - `@MainActor final class FillController { func fill(_ item: ItemRef, mode: FillMode, target: FillTarget) async -> FillOutcome }`
  - `enum FillOutcome: Equatable { case filled, cancelled, stopped(FillError) }`
  - `@MainActor protocol FillConfirming { func confirm(host: String?) async -> Bool }` ve gerçek `FillConfirmPrompt`.
  - `@MainActor protocol FrontmostReading { func frontmostPid() -> pid_t? }`
  - `Settings.copyTOTPAfterFill: Bool = true`, anahtar `"copyTOTPAfterFill"`.
  - `SearchModel.canFill: Bool` (hedef var ve seçili satır `login`).

- [ ] **Step 1: Testleri yaz** (sahte sürücü, sahte okuyucu, sahte onay, sahte izin, `FakeVault`)
  - `testFillStopsWhenFrontmostAppChanged`: panel kapandıktan sonra `frontmostPid()` farklı bir değer döner → sonuç `.stopped(.targetChanged)`, sürücüde hiçbir çağrı yok.
  - `testFillAsksWhenPageChanged`: hedef `.safari`, `pageURL` ilk okumada `https://example.com`, doldurma anında `https://evil.example.net` döner, `pageMatchResult = .noMatch` → onay `host: "evil.example.net"` ile istenir. Onay `false` → `.cancelled`, sürücüde çağrı yok.
  - `testFillAsksWhenURLUnreadable`: `pageURL` `nil` → onay `host: nil` ile istenir. Onay `true` → doldurma çalışır.
  - `testMatchingPageFillsWithoutPrompt`: `.matches` → onay istenmez, adımlar çalışır.
  - `testNativeAppSkipsPageCheck`: hedef tarayıcı değil → `pageMatches` çağrılmaz.
  - `testFillWithoutPermissionShowsNotice`: `isTrusted == false` → `requestPrompt()` bir kez çağrılır, sonuç `.stopped(.notTrusted)`, panel kapanmaz, sürücüde çağrı yok.
  - `testRepromptDeclinedFillsNothing`: reprompt öğesi, onay reddedilir → `.cancelled`.
  - `testValuesAreReadForFill`: `FakeVault` `reveal` çağrılarının hepsi `purpose: .fill`.
  - `testCopiesTOTPAfterFill`: öğede TOTP var ve ayar açık → doldurmadan sonra kod panoya kopyalanır (`Clipboard` sahte panosu). Ayar kapalı → kopyalanmaz.
  - `testRecordsUseAfterFill`: başarılı doldurma `recordUse` çağırır.
  - `SearchModelTests.testEnterFillsWhenTargetExists`: hedef var, satır `login` → `Enter` `fill(mode: .login)` çağırır. Hedef yok → bugünkü kopyalama çalışır. Satır `card` → kopyalama çalışır.
  - `SearchModelTests.testFillShortcuts`: `⌘↩` → `.loginAndSubmit`, `⌥↩` → `.totp`. `⌥↩` TOTP'si olmayan satırda hiçbir şey yapmaz.
  - `SettingsTests.testCopyTOTPAfterFillDefaultsOn`: varsayılan `true`, kaydedilir ve geri okunur.
- [ ] **Step 2:** `APP_TEST` çalıştır. Testler başarısız olur.
- [ ] **Step 3:** `FillController.fill` sırası:
  1. İzin yoksa: `requestPrompt()` (uygulama oturumunda bir kez), `.stopped(.notTrusted)`.
  2. Reprompt öğesinde `withReprompt` onayı. Red → `.cancelled`.
  3. Tarayıcı hedefinde URL tekrar okunur ve `pageMatches` çağrılır. `.matches` dışındaki her sonuçta veya URL yoksa `confirm(host:)`. Red → `.cancelled`.
  4. Değerler `reveal(..., purpose: .fill)` ile okunur (`username`, `password` veya `totp` kodu).
  5. Panel kapanır. En çok 500 ms boyunca her 10 ms'de bir öne çıkan uygulama ve panelin anahtar durumu okunur. Hedef `pid` öne çıkmazsa `.stopped(.targetChanged)` (güvenlik kontrolü 1).
  6. `focusedField`, `FillPlan.steps`, `runFill`. `nil` adım → `.stopped(.needsPasswordField)`.
  7. Değerler bırakılır. `recordUse`. Ayar açıksa ve öğede TOTP varsa kod kopyalanır.
- [ ] **Step 4:** Sonuç `.stopped` ise mesaj, Plan 3'teki HUD ile ekranın ortasında gösterilir (panel kapalıysa). `.notTrusted` mesajı panel açıkken panelin bildirim satırında görünür ve "Open System Settings" düğmesi `openSettings()` çağırır.
- [ ] **Step 5:** `FillConfirmPrompt` Plan 3'teki `RepromptPrompt` ile aynı pencere davranışını kullanır (R11). Metin: "Fill on \(host)?" ve açıklama "The site does not match this login." Host yoksa "Fill on an unknown site?". Düğmeler "Fill" ve "Cancel" (varsayılan `Cancel`). TR: "\(host) sitesine doldurulsun mu?", "Site bu login öğesi ile eşleşmiyor.", "Bilinmeyen bir siteye doldurulsun mu?", "Doldur", "Vazgeç".
- [ ] **Step 6:** Kısayollar ve ipuçları: `↩` doldur (`canFill` ise, yoksa bugünkü davranış), `⌘↩` doldur ve gönder, `⌥↩` doğrulama kodunu doldur. Alt ipucu satırı `canFill` iken "↩ Fill", "⌘↩ Fill and submit", "⌥↩ Fill code", "⌘C Copy password" gösterir. TR: "Doldur", "Doldur ve gönder", "Kodu doldur", "Şifreyi kopyala".
- [ ] **Step 7:** Ayarlar penceresine "Copy the verification code after fill" düğmesini ekle. TR: "Doldurmadan sonra doğrulama kodunu kopyala".
- [ ] **Step 8:** `APP_TEST` geçer. Commit: `feat(app): fill the front app with safety checks`

### Task 6: Plan 3 açık konuları ve performans log'u

**Files:**
- Create: `app/QuickVault/App/Perf.swift`
- Modify: `app/QuickVault/Accounts/UnlockModel.swift`, `app/QuickVault/Accounts/AccountWindows.swift`, `app/QuickVault/Panel/PanelController.swift`, `SearchModel.swift`, `app/QuickVault/Biometrics/BiometricUnlock.swift`, `app/QuickVault/Fill/FillController.swift`
- Test: `UnlockModelTests.swift`, `AccountWindowsTests.swift`, `app/QuickVaultTests/PerfTests.swift`

**Interfaces:**
- Produces: `enum Perf { static func measure<T>(_ name: StaticString, _ body: () throws -> T) rethrows -> T; static func begin(_ name: StaticString) -> PerfToken; static func end(_ token: PerfToken) }`. Log: `Logger(subsystem: "org.quickvault.QuickVault", category: "perf")`, seviye `.notice`, metin `"<name> <ms> ms"`. Ölçüm adları: `PanelShow`, `SearchKeystroke`, `TouchIDUnlock` (sistem ekranı hariç), `FillTotal`.

- [ ] **Step 1: Testleri yaz**
  - `testUnlockSucceedsWhenOnlyAnotherAccountLocked` (M-2 başarı yolu): kilit açma sırasında yalnızca başka bir hesap kilitlenir ve bu hesap açılır → hesap açık kalır, `onUnlocked` çağrılır, Touch ID kaydı yapılır.
  - `testAfterUnlockRunsOnlyForItsAccount`: `showUnlock(account: alice, afterUnlock:)` açılır, kullanıcı seçicide `bob` seçer ve açar → `afterUnlock` çalışmaz, panel davranışı çalışır.
  - `testPerfNamesOnly`: `Perf` log metni ad ve sayıdan başka bir şey içermez (biçim fonksiyonu `Perf.message(name:milliseconds:)` test edilir: `"PanelShow 12 ms"`).
- [ ] **Step 2:** `APP_TEST` çalıştır. Testler başarısız olur.
- [ ] **Step 3:** `UnlockModel.unlock()`: kilit yarışında sonuç başarılı ise önce `appState.lockAffects(account.id, since: generation)` okunur. Bu hesabı etkilemiyorsa hesap açık kalır ve başarı yolu çalışır. Etkiliyorsa bugünkü `relock` çalışır.
- [ ] **Step 4:** `AccountWindows.showUnlock`: `afterUnlock` yalnızca açılan hesap `account?.id` ise çalışır.
- [ ] **Step 5:** `Perf` ekle ve dört ölçüm noktasına bağla.
- [ ] **Step 6:** `APP_TEST` geçer. Commit: `fix(app): close the Plan 3 unlock gaps and log timings`

Not: `UnlockModel` `sessionExpired` döngüsü ve "Touch ID sonrası panel anahtar olur" konuları Plan 3 denemesinde görülmedi. Bunlar bu planda değişmez (Ruling, ledger'a yazılır).

### Task 7: Kullanıcının Mac'inde deneme

**Files:**
- Create: `docs/trials/2026-12-fill-trial.md`

- [ ] **Step 1:** Controller `scripts/build-core.sh release`, `xcodegen generate` ve Release derlemesini çalıştırır, uygulamayı `build/QuickVault.app` konumuna kopyalar. `CORE_TEST` ve `APP_TEST` geçer. `lipo -info` `x86_64 arm64` gösterir.
- [ ] **Step 2:** Kullanıcıya not: ad-hoc imza her derlemede değişir. Bu yüzden macOS Accessibility iznini her yeni derlemede tekrar ister. Kalıcı çözüm Plan 5'teki sabit imzadır.
- [ ] **Step 3:** Kullanıcı denemeyi yapar. Kontrol listesi:
  1. Safari, Chrome ve Firefox'ta bir giriş sayfasında panel eşleşen öğeyi en üstte "Önerilen" etiketi ile gösterir.
  2. Bir uygulamada (örnek: Mail) panel adı uyan öğeyi en üstte gösterir.
  3. `↩` kullanıcı adını ve şifreyi doldurur. `⌘↩` formu da gönderir. `⌥↩` doğrulama kodunu doldurur.
  4. İmleç şifre alanında iken yalnızca şifre yazılır.
  5. Eşleşmeyen bir sitede onay ekranı sitenin adını gösterir. "Vazgeç" hiçbir şey yazmaz.
  6. Panel açıkken başka bir uygulamaya geçip `↩` basılırsa hiçbir şey yazılmaz ve mesaj görünür.
  7. Türkçe klavyede `ğüşiöç` içeren bir şifre doğru yazılır.
  8. Doldurmadan sonra doğrulama kodu panoya kopyalanır.
  9. Accessibility izni kapalı iken mesaj ve "Sistem Ayarları'nı aç" düğmesi görünür.
- [ ] **Step 4:** Ölçümler. Controller bu iki komutu kullanıcının Mac'inde kendisi çalıştırır (yalnızca okuma):
  - `log show --last 15m --predicate 'subsystem == "org.quickvault.QuickVault" AND category == "perf"'`
  - 5 dakika boşta kaldıktan sonra: `ps -o rss=,%cpu= -p "$(pgrep -x QuickVault)"`
  Hedefler spec 8 bölümündedir.
- [ ] **Step 5:** `docs/trials/2026-12-fill-trial.md` dosyasına yalnızca geçti veya kaldı sonuçlarını ve sayıları yaz. Öğe adı, site adresi veya e-posta yazma. Commit: `docs: add the fill trial report`
