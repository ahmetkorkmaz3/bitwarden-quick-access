# QuickVault Plan 5: dağıtım ve CI

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Başka kişiler QuickVault'u bir DMG veya Homebrew ile kurar ve Sparkle ile günceller. Her sürüm aynı kendi imzalı sertifika ile imzalanır, bu yüzden Accessibility izni güncellemeden sonra da kalır (spec bölüm 10, "Hesap olmadan" yolu).

**Architecture:** Bir kez oluşturulan kendi imzalı bir kod imzalama sertifikası (`QuickVault Self-Signed`) kullanıcının Keychain'inde ve GitHub secret'larında durur. Xcode uygulamayı ad-hoc derler, sonra `scripts/sign-app.sh` uygulamayı içten dışa bu sertifika ile imzalar. Sparkle 2 uygulamaya Swift Package olarak girer. Güncelleme beslemesi (`appcast.xml`) her GitHub Release'in bir dosyasıdır. GitHub Actions iki iş akışı çalıştırır: her push için testler, her `v*` etiketi için sürüm. Homebrew cask bu deponun `Casks/` klasöründedir.

**Tech Stack:** Bash, `openssl`, `security`, `codesign`, `hdiutil`, `xmllint`, Sparkle 2 (`SPUStandardUpdaterController`, `sign_update`), XcodeGen paketleri, GitHub Actions (`ubuntu-latest`, `macos-latest`), `actionlint`, Homebrew (`brew style`), Swift 6.4, XCTest.

**Spec:** `docs/superpowers/specs/2026-12-16-bitwarden-quick-access-design.md` (bölüm 5 "Dağıtım", bölüm 10)
**Önceki plan:** `docs/superpowers/plans/2026-12-17-quickvault-plan-4-context-fill.md` (tamamlandı, deneme `docs/trials/2026-12-fill-trial.md`)

## Plan dizisindeki yeri

| Plan | İçerik | Durum |
|---|---|---|
| 1–4 | Çekirdek, uygulama, öneri ve doldurma | Bitti |
| **5 (bu plan)** | Sabit imza, Sparkle, DMG, sürüm iş akışı, Homebrew, belgeler | Şimdi |
| Sonra | Plan 4 bulgu A, ilk genel sürüm kararı | Plan 5 sonrası |

## Global Constraints

- Plan 3 ve Plan 4'ün Global Constraints bölümleri geçerlidir (salt okunur, diske çözülmüş veri yok, macOS 14 universal, xcstrings İngilizce ve Türkçe, VoiceOver etiketi, commit trailer `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`).
- **Apple Developer hesabı yok (kullanıcının kararı).** Notarize yok. `ENABLE_HARDENED_RUNTIME` `NO` kalır (benim kararım: notarize olmadan hardened runtime Gatekeeper'a fayda vermez, kendi imzalı sertifikada takım kimliği olmadığı için kütüphane doğrulaması sorun çıkarır).
- **Bir sertifika, her sürüm:** Sertifikanın ortak adı `QuickVault Self-Signed`. Her sürüm ve her yerel Release derlemesi bu sertifika ile imzalanır. Uygulamanın designated requirement değeri `identifier "org.quickvault.QuickVault" and certificate leaf = H"<sha1>"` biçimindedir ve sürümler arasında değişmez.
- **Gizli değerler:** Sertifikanın özel anahtarı, `.p12` şifresi ve Sparkle EdDSA özel anahtarı yalnızca kullanıcının Keychain'inde ve GitHub secret'larında durur. Git'e, log'a, commit mesajına ve sohbete girmez. Secret'ları kullanıcı kendisi oluşturur ve kendisi girer (`gh secret set`). Ajan bu değerleri okumaz ve yazdırmaz.
- **Secret adları:** `QV_SIGNING_P12_BASE64`, `QV_SIGNING_P12_PASSWORD`, `QV_SPARKLE_ED_PRIVATE_KEY`.
- **Ürün adı:** Ürün adında, cask adında ve uygulama dosya adında "Bitwarden" kelimesi yok. Cask adı `quickvault`. DMG adı `QuickVault-<sürüm>.dmg`.
- **Telemetri yok:** Sparkle `SUEnableSystemProfiling` `NO`. Uygulama güncelleme için yalnızca besleme URL'sine ve indirme URL'sine bağlanır.
- **Besleme URL'si (benim kararım, spec "GitHub Pages" der):** `https://github.com/ahmetkorkmaz3/bitwarden-quick-access/releases/latest/download/appcast.xml`. Gerekçe: ayrı bir `gh-pages` dalı ve Pages ayarı gerekmez. Bedeli: beslemede yalnızca son sürüm var ve ön sürüm kanalı yok. URL yalnızca `project.yml` içinde bir kez yazılır (`QV_FEED_URL`).
- **Sürüm numaraları:** Etiket `vX.Y.Z` (yalnızca rakam). `CFBundleShortVersionString` = `X.Y.Z`. `CFBundleVersion` = `git rev-list --count HEAD` (her commit ile artar, Sparkle bunu karşılaştırır).
- **GitHub Actions:** Üçüncü taraf action'lar commit SHA ile sabitlenir (yorumda sürüm adı). İş akışı izinleri en az düzeydedir: `ci.yml` için `contents: read`, `release.yml` için `contents: write`.
- **Uygulama kimlikleri değişmez:** `org.quickvault.QuickVault`, `org.quickvault.QuickVaultCore`.
- Belgeler ve hata metinleri ASD-STE100 kuralına uyar: `python3 /Users/ahmetkorkmaz3/.agents/skills/asd-ste100/scripts/ste-lint.py --fail-over 2.5 DOSYA`.

## Review Focus

1. **Bir güncellemeden sonra Accessibility izni kaybolur:** Beklenen: aynı sertifika ile imzalanan yeni derlemenin designated requirement değeri eskisi ile aynıdır, izin kalır. Test: Task 2, `scripts/tests/sign-app-test.sh` ("same requirement after rebuild"). Deneme: Task 7.
2. **Secret'lar eksik (fork'tan gelen bir PR veya ayarlanmamış depo) iken sürüm iş akışı çalışır:** Beklenen: iş akışı derlemeden önce durur, eksik secret'ın adını yazar (değerini yazmaz), ad-hoc imzalı bir sürüm yayınlanmaz. Test: Task 5, `scripts/tests/check-release-env-test.sh`.
3. **Etiket biçimi yanlış (`v1.2`, `v1.2.3-beta`, `1.2.3`):** Beklenen: `version.sh` hata ile durur. Test: Task 4, `scripts/tests/version-test.sh`.
4. **CI depoyu sığ (shallow) klonlar:** Beklenen: `git rev-list --count` 1 döner ve Sparkle güncellemeyi görmez. `version.sh` sığ bir depoda hata verir. Test: Task 4, `scripts/tests/version-test.sh` ("shallow clone").
5. **Kullanıcı ayarlarına uzak bir besleme URL'si yazılır:** Beklenen: uygulama yalnızca `127.0.0.1` veya `localhost` için geçersiz kılmayı kabul eder, diğerlerini yok sayar. Test: Task 3, `testFeedOverrideAcceptsOnlyLoopback`.

---

## Dosya yapısı

```
.github/workflows/ci.yml            (yeni) push ve PR testleri, haftalık çalışma
.github/workflows/release.yml       (yeni) v* etiketinde sürüm
.github/ISSUE_TEMPLATE/bug_report.yml (yeni)
Casks/quickvault.rb                 (yeni) Homebrew cask
scripts/build-core.sh               (değişir) kullanılmayan xcframework adımı silinir
scripts/signing/make-cert.sh        (yeni) kendi imzalı sertifikayı bir kez oluşturur
scripts/sign-app.sh                 (yeni) uygulamayı içten dışa imzalar
scripts/build-app.sh                (yeni) yerel Release derlemesi ve imza
scripts/version.sh                  (yeni) etiketten sürüm numaraları
scripts/make-dmg.sh                 (yeni)
scripts/make-appcast.sh             (yeni)
scripts/check-release-env.sh        (yeni)
scripts/update-cask.sh              (yeni)
scripts/tests/*.sh                  (yeni) betik testleri
app/project.yml                     (değişir) Sparkle paketi, QV_FEED_URL, QV_SPARKLE_PUBLIC_KEY
app/QuickVault/Info.plist           (değişir) SU* anahtarları
app/QuickVault/Updates/AppUpdater.swift (yeni)
app/QuickVault/MenuBar/StatusItemController.swift (değişir) "Check for Updates…"
app/QuickVault/Settings/SettingsWindow.swift, SettingsModel.swift (değişir) otomatik denetim
README.md, SECURITY.md, docs/RELEASING.md (yeni)
docs/trials/2026-12-update-trial.md (Task 7)
```

## Ortak komutlar

- `CORE_TEST`, `APP_TEST` ve Release komutu Plan 4'teki gibidir.
- `SCRIPT_TEST`: `for t in scripts/tests/*-test.sh; do bash "$t" || exit 1; done`. Her test betiği geçici bir klasörde çalışır ve sonunda `PASS <ad>` yazar.
- `WF_LINT`: `actionlint .github/workflows/*.yml` (`brew install actionlint`).

---

### Task 1: CI iş akışı ve build-core temizliği

**Files:**
- Create: `.github/workflows/ci.yml`
- Modify: `scripts/build-core.sh` (adım 5, xcframework)

**Interfaces:**
- Produces: `ci.yml` iş adları `core`, `app`. Task 5 aynı kurulum adımlarını kullanır.

- [ ] **Step 1:** `scripts/build-core.sh` içindeki xcframework adımını (adım 5) ve dosya başındaki açıklamasını sil. Kimse `build/QuickVaultFFI.xcframework` dosyasını kullanmaz (Plan 3 notu). `APP_TEST` geçer.
- [ ] **Step 2:** `ci.yml` yaz. Tetikleyiciler: `push`, `pull_request`, `schedule` (`cron: "0 6 * * 1"`, spec 5: düzenli entegrasyon testi), `workflow_dispatch`. `permissions: contents: read`.
  - `core` işi (`ubuntu-latest`): `services.vaultwarden` = `vaultwarden/server:1.37.5`, port `8099:80`, ortam değişkenleri `scripts/vaultwarden-up.sh` ile aynı. Adımlar: checkout, Rust (`rust-toolchain.toml`), `cargo clippy --workspace --all-targets -- -D warnings`, `QV_VAULTWARDEN_URL=http://127.0.0.1:8099 cargo test --workspace --release`. Vaultwarden hazır olana kadar `curl -fs .../alive` ile en çok 30 saniye bekle.
  - `app` işi (`macos-latest`): checkout, Rust ve iki Apple hedefi, `brew install xcodegen`, `scripts/build-core.sh release`, `APP_TEST`. Xcode seçimi: `/Applications/Xcode_27*.app` varsa onu seç. Yoksa iş "Xcode 27 not found on the runner" mesajı ile durur.
- [ ] **Step 3:** `WF_LINT` hatasız geçer.
- [ ] **Step 4:** Commit: `ci: add the test workflow`
- [ ] **Step 5 (onay gerekir):** Controller kullanıcıdan izin ister, sonra dalı `origin`'e gönderir ve `gh run watch` ile sonucu okur. İki iş de geçer. Runner'da Xcode 27 yoksa: Swift sürümünü düşürme. Bunu ledger'a kural olarak yaz ve `app` işini `continue-on-error: true` yap. Bedeli: uygulama testleri CI'da çalışmaz, yalnızca yerelde çalışır.

### Task 2: Kendi imzalı sertifika ve imzalama

**Files:**
- Create: `scripts/signing/make-cert.sh`, `scripts/sign-app.sh`, `scripts/build-app.sh`, `scripts/tests/sign-app-test.sh`

**Interfaces:**
- Produces:
  - `scripts/signing/make-cert.sh OUT_DIR`: `QuickVault Self-Signed` sertifikasını oluşturur (RSA 3072, 3650 gün, `extendedKeyUsage = codeSigning`, `keyUsage = digitalSignature`). Kullanıcının login Keychain'ine ekler ve `OUT_DIR/quickvault-signing.p12` yazar. `.p12` şifresini kullanıcıya terminalde sorar (`read -s`), dosyaya veya ekrana yazmaz. `OUT_DIR` deponun içinde ise hata verir.
  - `scripts/sign-app.sh IDENTITY APP_PATH [KEYCHAIN]`: içten dışa imzalar: önce `*.xpc`, sonra iç `*.app` ve `Autoupdate`, sonra her `*.framework`, en son `APP_PATH`. `--deep` kullanmaz. Sonunda `codesign --verify --strict --deep` çalıştırır.
  - `scripts/build-app.sh [VERSION BUILD]`: `build-core.sh release`, `xcodegen generate`, Release derlemesi (ad-hoc), `build/QuickVault.app` kopyası. Keychain'de `QuickVault Self-Signed` varsa `sign-app.sh` ile imzalar, yoksa "signing identity not found, the app stays ad-hoc signed" yazar.

- [ ] **Step 1: Testi yaz.** `scripts/tests/sign-app-test.sh`: geçici bir Keychain oluşturur, içine geçici bir test sertifikası koyar (aynı `openssl` ayarları, ad `QV Test Signing`). Release uygulamasını iki kez imzalar: ikincisinde uygulamaya bir dosya ekler (yeni derlemeyi taklit eder). Kontroller:
  - `codesign -d -r- APP` çıktısı `identifier "org.quickvault.QuickVault"` ve `certificate leaf = H"` içerir.
  - İki imzanın designated requirement metni aynıdır ("same requirement after rebuild").
  - `codesign --verify --strict --deep APP` 0 döner.
  - Sonunda geçici Keychain silinir (`trap`).
- [ ] **Step 2:** `SCRIPT_TEST` çalıştır. Test başarısız olur (betikler yok).
- [ ] **Step 3:** Üç betiği yaz.
- [ ] **Step 4:** `SCRIPT_TEST` geçer.
- [ ] **Step 5:** Commit: `build: sign the app with one self-signed certificate`

### Task 3: Sparkle ve güncelleme arayüzü

**Files:**
- Modify: `app/project.yml`, `app/QuickVault/Info.plist`, `app/QuickVault/Localizable.xcstrings`
- Create: `app/QuickVault/Updates/AppUpdater.swift`
- Modify: `app/QuickVault/MenuBar/StatusItemController.swift`, `app/QuickVault/Settings/SettingsModel.swift`, `app/QuickVault/Settings/SettingsWindow.swift`, uygulama başlangıcı (`App/`)
- Test: `app/QuickVaultTests/AppUpdaterTests.swift`, var olan menü ve ayar testleri

**Interfaces:**
- Produces:
  - `@MainActor protocol AppUpdating: AnyObject { var canCheckForUpdates: Bool { get }; var automaticallyChecks: Bool { get set }; func checkForUpdates() }`
  - `final class SparkleUpdater: NSObject, AppUpdating, SPUUpdaterDelegate`: `SPUStandardUpdaterController(startingUpdater: true, ...)` sarar. XCTest altında oluşturulmaz.
  - `enum FeedOverride { static func url(from value: String?) -> URL? }`: yalnızca `http` veya `https` şemalı ve host değeri `127.0.0.1` veya `localhost` olan bir URL döndürür. `SparkleUpdater.feedURLString(for:)` bunu `UserDefaults` anahtarı `QVUpdateFeedOverride` ile kullanır, `nil` ise Sparkle `SUFeedURL` kullanır. Amaç: Task 7 denemesi yerel bir besleme kullanır.

- [ ] **Step 1: Testleri yaz.**
  - `testFeedOverrideAcceptsOnlyLoopback`: `http://127.0.0.1:8000/appcast.xml` ve `http://localhost:8000/a.xml` kabul; `https://example.com/appcast.xml`, `http://127.0.0.1.example.com/a.xml`, `file:///tmp/a.xml`, `""`, `nil` → `nil`.
  - Menü testi: menüde `identifier == "checkForUpdates"` olan bir öğe "Settings…" öğesinden önce gelir. Tıklama `FakeUpdater.checkCount` değerini 1 yapar. `canCheckForUpdates == false` iken öğe pasiftir.
  - Ayar testi: "Check for updates automatically" düğmesi `FakeUpdater.automaticallyChecks` değerini okur ve yazar.
- [ ] **Step 2:** `APP_TEST` çalıştır. Testler başarısız olur.
- [ ] **Step 3:** `project.yml`: `packages: Sparkle` (`https://github.com/sparkle-project/Sparkle`, `exactVersion`: çalışma anındaki en son 2.x sürümü, ledger'a yaz). `QuickVault` hedefine bağımlılık. Ayarlar: `QV_FEED_URL` (Global Constraints'teki URL), `QV_SPARKLE_PUBLIC_KEY` (Task 7'ye kadar boş metin, kullanıcı Task 7'de anahtarı oluşturunca controller doldurur). `Info.plist`: `SUFeedURL = $(QV_FEED_URL)`, `SUPublicEDKey = $(QV_SPARKLE_PUBLIC_KEY)`, `SUEnableSystemProfiling = false`. `SUEnableAutomaticChecks` yazılmaz: Sparkle ikinci açılışta kullanıcıya sorar.
- [ ] **Step 4:** `AppUpdater.swift`, menü öğesi ve ayar düğmesi. Metinler: "Check for Updates…" (TR "Güncellemeleri Denetle…"), "Check for updates automatically" (TR "Güncellemeleri otomatik denetle"). `QV_SPARKLE_PUBLIC_KEY` boş ise `SparkleUpdater` oluşturulmaz ve menü öğesi pasif kalır (anahtarsız bir güncelleme kabul edilmez).
- [ ] **Step 5:** `APP_TEST` geçer. Release derlemesi uyarısız. `Contents/Frameworks/Sparkle.framework` uygulamanın içindedir.
- [ ] **Step 6:** `scripts/tests/sign-app-test.sh` Sparkle'lı uygulama ile tekrar geçer (iç `.xpc` ve `Updater.app` imzalanır).
- [ ] **Step 7:** Commit: `feat(app): add Sparkle updates`

### Task 4: Sürüm numarası, DMG ve appcast

**Files:**
- Create: `scripts/version.sh`, `scripts/make-dmg.sh`, `scripts/make-appcast.sh`
- Test: `scripts/tests/version-test.sh`, `scripts/tests/dmg-appcast-test.sh`

**Interfaces:**
- Produces:
  - `scripts/version.sh TAG` → stdout iki satır: `MARKETING=X.Y.Z` ve `BUILD=<git rev-list --count HEAD>`. `TAG` `^v[0-9]+\.[0-9]+\.[0-9]+$` ile eşleşmezse veya `git rev-parse --is-shallow-repository` `true` ise çıkış kodu 1 ve stderr'de neden.
  - `scripts/make-dmg.sh APP_PATH VERSION OUT_DIR [IDENTITY]` → `OUT_DIR/QuickVault-VERSION.dmg` (UDZO, içinde `QuickVault.app` ve `/Applications` bağlantısı, birim adı `QuickVault VERSION`). `IDENTITY` verilirse DMG de imzalanır.
  - `scripts/make-appcast.sh VERSION BUILD URL LENGTH ED_SIGNATURE > appcast.xml` → tek `<item>` içeren Sparkle RSS: `sparkle:version` = BUILD, `sparkle:shortVersionString` = VERSION, `sparkle:minimumSystemVersion` = `14.0`, `enclosure url/length/type="application/octet-stream"/sparkle:edSignature`. Değerler XML için kaçışlanır.

- [ ] **Step 1: Testleri yaz.**
  - `version-test.sh`: geçici bir depoda 3 commit ve `v1.2.3` → `MARKETING=1.2.3`, `BUILD=3`. `v1.2`, `v1.2.3-beta`, `1.2.3` → çıkış 1. `git clone --depth 1` ile alınan bir kopyada → çıkış 1 ("shallow clone").
  - `dmg-appcast-test.sh`: küçük bir sahte `QuickVault.app` ile DMG yapar. `hdiutil attach -readonly -nobrowse` ile açar, `QuickVault.app` ve `Applications` bağlantısını kontrol eder, `detach` eder. Appcast `xmllint --noout` ile geçer ve beş değeri içerir. `&` içeren bir URL kaçışlanır.
- [ ] **Step 2:** `SCRIPT_TEST` başarısız olur.
- [ ] **Step 3:** Üç betiği yaz.
- [ ] **Step 4:** `SCRIPT_TEST` geçer.
- [ ] **Step 5:** Commit: `build: add the version, DMG and appcast scripts`

### Task 5: Sürüm iş akışı ve Homebrew cask

**Files:**
- Create: `.github/workflows/release.yml`, `scripts/check-release-env.sh`, `scripts/update-cask.sh`, `Casks/quickvault.rb`
- Test: `scripts/tests/check-release-env-test.sh`, `scripts/tests/update-cask-test.sh`

**Interfaces:**
- Consumes: Task 2, 3 ve 4 betikleri.
- Produces:
  - `scripts/check-release-env.sh`: üç secret ortam değişkeni de dolu değilse çıkış 1 ve her eksik değişken için `missing: <AD>` yazar. Değer yazmaz.
  - `scripts/update-cask.sh VERSION SHA256 [CASK_PATH]`: cask dosyasındaki `version` ve `sha256` satırlarını değiştirir. Biçim yanlışsa (sürüm `X.Y.Z` değil, SHA256 64 küçük onaltılık karakter değil) çıkış 1.

- [ ] **Step 1: Testleri yaz.**
  - `check-release-env-test.sh`: hiç değişken yok → çıkış 1, üç `missing:` satırı. Yalnızca biri eksik → bir satır. Hepsi dolu → çıkış 0. Çıktı test değerlerini içermez.
  - `update-cask-test.sh`: geçici bir cask kopyasında `1.2.3` ve geçerli bir SHA256 → iki satır değişir, başka satır değişmez. Yanlış biçim → çıkış 1, dosya değişmez.
- [ ] **Step 2:** `SCRIPT_TEST` başarısız olur.
- [ ] **Step 3:** Betikleri ve cask'ı yaz. Cask: `cask "quickvault"`, `url "https://github.com/ahmetkorkmaz3/bitwarden-quick-access/releases/download/v#{version}/QuickVault-#{version}.dmg"`, `name "QuickVault"`, `desc "Quick Access search and fill for Bitwarden vaults"`, `homepage` depo adresi, `depends_on macos: ">= :sonoma"`, `auto_updates true`, `app "QuickVault.app"`, `zap trash: ["~/Library/Application Support/QuickVault", "~/Library/Preferences/org.quickvault.QuickVault.plist"]`, `caveats`: ilk açılışta Sistem Ayarları > Gizlilik ve Güvenlik > "Yine de Aç", sonra Accessibility izni. Karantina özniteliğini silen bir `postflight` yoktur (benim kararım: Gatekeeper kararını kullanıcı verir).
- [ ] **Step 4:** `release.yml`: tetikleyici `push: tags: ["v*.*.*"]`, `macos-latest`, `permissions: contents: write`, `concurrency: release`. Adımlar sırası:
  1. `check-release-env.sh` (secret'lar `env` ile verilir).
  2. Checkout `fetch-depth: 0`, `version.sh "$GITHUB_REF_NAME"`.
  3. Geçici Keychain: rastgele şifre (`openssl rand`), `.p12` dosyası `$RUNNER_TEMP` içine yazılır, içe aktarılır, dosya hemen silinir. `set +x`.
  4. Rust, xcodegen, `build-core.sh release`, Release derlemesi (`MARKETING_VERSION`, `CURRENT_PROJECT_VERSION` değişkenleri ile).
  5. `sign-app.sh "QuickVault Self-Signed" APP KEYCHAIN`, sonra `codesign -d -r-` çıktısında `certificate leaf = H"` kontrolü.
  6. `make-dmg.sh` (imzalı).
  7. Sparkle araçlarını Sparkle'ın GitHub sürümünden indir (Task 3'teki aynı sürüm, SHA-256 iş akışında sabit). `sign_update --ed-key-file -` (anahtar stdin ile), `make-appcast.sh`.
  8. `gh release create "$GITHUB_REF_NAME" DMG appcast.xml --title ... --generate-notes`.
  9. `update-cask.sh`, cask değişikliğini `main` dalına commit et ve gönder (`github-actions[bot]`).
  10. `if: always()` ile geçici Keychain'i sil.
- [ ] **Step 5:** `ci.yml` `app` işine `brew style Casks/quickvault.rb` adımını ekle.
- [ ] **Step 6:** `SCRIPT_TEST`, `WF_LINT` ve `brew style Casks/quickvault.rb` geçer.
- [ ] **Step 7:** Commit: `ci: add the release workflow and the Homebrew cask`

### Task 6: Belgeler

**Files:**
- Create: `README.md`, `SECURITY.md`, `docs/RELEASING.md`, `.github/ISSUE_TEMPLATE/bug_report.yml`, `.github/ISSUE_TEMPLATE/config.yml`

- [ ] **Step 1:** `README.md` (İngilizce): ilk satır "QuickVault: Quick Access for Bitwarden on macOS". Bitwarden ile resmi bir bağ olmadığını yazar ve Bitwarden logosunu kullanmaz. Bölümler: özellikler (spec 2'deki 15 madde, kısa), kurulum (DMG ve `brew tap ahmetkorkmaz3/quickvault https://github.com/ahmetkorkmaz3/bitwarden-quick-access` ve `brew install --cask quickvault`), ilk açılış ("Yine de Aç" ve Accessibility), uygulama eşleştirme kuralı `macapp://<bundle id>` (Plan 4), gizlilik (telemetri yok, sunucuya yazmaz, güncelleme denetimi yalnızca GitHub'a gider), kaynaktan derleme (`scripts/build-app.sh`), lisans GPL-3.0.
- [ ] **Step 2:** `SECURITY.md`: açıklar GitHub'ın özel güvenlik açığı bildirimi ile bildirilir. Kapsam: şifre yanlış alana yazılır, çözülmüş veri diske yazılır, sunucuya yazma, güncelleme imzası atlanır. Kasa verisi veya şifre gönderilmez.
- [ ] **Step 3:** `bug_report.yml`: macOS sürümü, QuickVault sürümü, sunucu türü (bitwarden.com, bitwarden.eu, self-hosted, Vaultwarden), adımlar, beklenen ve olan. Formun başında "Do not paste passwords, item names, site addresses or email addresses." uyarısı. `config.yml` güvenlik bildirimini `SECURITY.md` adresine yönlendirir.
- [ ] **Step 4:** `docs/RELEASING.md` (strict STE, numaralı adımlar): bir kerelik kurulum (sertifika `make-cert.sh`, Sparkle `generate_keys`, açık anahtarı `project.yml` dosyasına yazma, üç secret'ı `gh secret set` ile kullanıcının girmesi, `.p12` dosyasının güvenli yedeği), bir sürüm çıkarma (etiket, iş akışını izleme, cask commit'ini kontrol etme), sertifika kaybolursa ne olur (her kullanıcı Accessibility iznini bir kez tekrar verir).
- [ ] **Step 5:** Dört belge STE lint'ten geçer.
- [ ] **Step 6:** Commit: `docs: add the README, the security policy and the release runbook`

### Task 7: Kullanıcı denemesi (güncelleme yolu)

**Files:**
- Create: `docs/trials/2026-12-update-trial.md`

- [ ] **Step 1 (kullanıcı):** Kullanıcı kendi Mac'inde `scripts/signing/make-cert.sh ~/QuickVault-signing` ve Sparkle `generate_keys` çalıştırır. Controller açık anahtarı `project.yml` dosyasına yazar ve commit eder. Özel anahtarlar Mac'ten çıkmaz.
- [ ] **Step 2:** Controller `scripts/build-app.sh 0.1.0 1` ile imzalı bir derleme yapar. Kullanıcı onu `/Applications` içine kopyalar, açar ve Accessibility iznini verir. Bir doldurma çalışır.
- [ ] **Step 3:** Controller `scripts/build-app.sh 0.1.1 2`, `make-dmg.sh`, `sign_update` (kullanıcının Keychain'indeki anahtar ile) ve `make-appcast.sh` ile yerel bir besleme hazırlar ve `python3 -m http.server 8000 --bind 127.0.0.1` ile sunar. Kullanıcı `defaults write org.quickvault.QuickVault QVUpdateFeedOverride http://127.0.0.1:8000/appcast.xml` çalıştırır.
- [ ] **Step 4 (kullanıcı):** Menüden "Check for Updates…". Kontrol listesi:
  1. Sparkle 0.1.1 sürümünü gösterir ve kurar.
  2. Uygulama yeniden açılır. `defaults read /Applications/QuickVault.app/Contents/Info CFBundleShortVersionString` `0.1.1` gösterir.
  3. Accessibility iznini tekrar vermeden doldurma çalışır.
  4. Touch ID ile kilit açma çalışır.
  5. İmzası bozuk bir besleme (`ED_SIGNATURE` değiştirilmiş) kurulmaz ve Sparkle hata gösterir.
- [ ] **Step 5:** Controller `defaults delete org.quickvault.QuickVault QVUpdateFeedOverride` komutunu kullanıcıya verir ve yerel sunucuyu durdurur.
- [ ] **Step 6:** Rapor yalnızca geçti veya kaldı ve sayılarla yazılır. Commit: `docs: add the update trial report`

---

## Bu planın dışında (kullanıcının kararı)

- Depoyu herkese açık yapmak. Gizli bir depoda `releases/latest/download` ve `brew tap` kimlik doğrulaması ister, bu yüzden başka kişiler için sürüm akışı ancak depo açık olunca çalışır.
- Depo adı: `bitwarden-quick-access` ürün adı değildir, ama spec ürün adında "Bitwarden" istemez. Depo adı değişirse besleme URL'si (`QV_FEED_URL`), cask URL'si ve README güncellenir. GitHub eski adresi yönlendirir.
- bitwarden.com ile CI entegrasyon testi gerçek bir test hesabı ister (spec 5). Hesabı ve secret'ları kullanıcı oluşturur.
- Plan 4 bulgu A (onay ekranından sonra odak okunamaz).
