# QuickVault Plan 6: arayüz yenileme

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Panel kısa bir arama çubuğu olarak açılır, değerleri sadece istenince okur ve gösterir, eylemleri `⌘K` menüsünde toplar. Bütün pencereler Bitwarden mavisine dayanan tek bir temayı kullanır.

**Architecture:** Yeni `Theme/Theme.swift` ve `Assets.xcassets` renkleri, ölçüleri ve ikonları tek yerde tutar. `SearchModel` yeni arayüz durumlarını alır (öneriler, ayrıntı, eylem menüsü, kısayol sayfası, panelde kilit açma). Mantık modelde, görünümler ince kalır. Panel boyu SwiftUI içeriğinin boyundan gelir, `SearchPanel.frame(on:contentHeight:)` üst kenarı sabit tutar.

**Tech Stack:** Swift 6, SwiftUI, AppKit, XcodeGen, XCTest, AppKit ile PNG üretimi (`NSImage`, `NSBitmapImageRep`), Xcode 27.3.

**Spec:** `docs/superpowers/specs/2026-12-17-ui-refresh-design.md`
**Önceki plan:** `docs/superpowers/plans/2026-12-17-quickvault-plan-5-distribution.md`

## Global Constraints

- macOS 14+, Swift 6 dil modu, `SWIFT_EMIT_LOC_STRINGS: YES`. Yeni metinler `String(localized:)` ile ve İngilizce.
- Çalışma klasörü: `/Users/ahmetkorkmaz3/projects/quickvault-ui-refresh`, dal `ui-refresh`. Push ve main'e birleştirme yok.
- Test komutu (her task sonunda): `cd app && xcodegen generate && xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -destination 'platform=macOS' test`. İlk çalıştırma Rust çekirdeğini derler (`RustCore` hedefi).
- Test sayısı 295'ten az olmaz. Davranışı bilerek değişen test, başında bir satırlık `// Plan 6:` yorumu ile nedenini yazar.
- Çözülmüş kasa verisi diske yazılmaz. İkon betiği ve ekran görüntüleri kasa verisi içermez.
- Bitwarden veya 1Password logosu, ikon dosyası yok. "Bitwarden" sadece hizmeti tanımlayan metinde.
- Panel `nonactivatingPanel` kalır. Her eylem klavye ile yapılabilir. VoiceOver her yeni görünümü okur. Renk tek başına bilgi taşımaz.
- Metin karşıtlığı en az 4.5:1. "Reduce motion" açıkken animasyon yok.
- Renk değerleri (spec 7.1): `brand` #175DDC / #5A8DEE, `brandDeep` #0E3781 / #0B2A63, `brandSoft` #E8F0FD / #1C2B4A, `surface` #FFFFFF / #1E2330, `surfaceRaised` #F5F7FB / #262C3B, `border` #E6EAF1 / #343B4D, `textPrimary` #1B1F27 / #E9ECF2, `textSecondary` #6B7487 / #9AA3B5, `success` #0E9F6E / #34C38F, `warning` #E08A00 / #F5A524, `danger` #D93F3F / #F06A6A. Tür renkleri: kimlik #7C3AED, SSH #475569, diğer #64748B.
- Ölçüler: köşe yarıçapı panel 14, kart ve satır 8, düğme 7. Boşluk ölçeği 4, 6, 8, 10, 12, 16, 20, 24. Panel genişliği 640 pt, liste en fazla 8 satır.

## Review Focus

1. **Yeniden istemli (reprompt) öğe ve ayrıntı:** `⌘I` ile açılan ayrıntı, gizli değeri ana parola istenmeden göstermez. TOTP kartı istemden önce maske gösterir. (Task 3 testi `testRepromptItemDetailKeepsTotpMasked`.)
2. **Panel açıkken kilitlenme:** ayrıntı, eylem menüsü veya kilit açma ekranı açıkken hesap kilitlenirse değerler bellekten silinir ve panel kilit ekranına döner. (Task 3 `testLockWhileDetailOpenClearsValues`, Task 5 `testLockWhileActionsOpenClosesMenu`.)
3. **Öneri ile yazma yarışı:** sayfa adresi geç gelir ve kullanıcı yazmaya başlamıştır. Öneriler kullanıcının sorgusunun sonuçlarını değiştirmez. (Task 3 `testLatePageURLDoesNotReplaceTypedResults`.)
4. **Uzun ad, uzun e-posta, çok hesap:** satır ve kilit ekranı tek satırda kesilir, panel genişliği değişmez. (Task 6 ekran görüntüsü kontrolü, Task 10 adım 3.)
5. **Doldurma modunda `↩`:** hedef uygulama varken `↩` doldurur, kopyalamaz. Satır ipucu "↩ Fill" yazar. (Task 4 `testRowHintInFillModeSaysFill`.)

---

## Dosya yapısı

| Dosya | Görev |
|-------|-------|
| `app/QuickVault/Theme/Theme.swift` (yeni) | Renk, ölçü, gölge sabitleri. `ItemKind.tint`. Ortak düğme ve kart biçimleri. |
| `app/QuickVault/Assets.xcassets` (yeni) | Renk setleri, `AccentColor`, `AppIcon`, `StatusIcon`, `StatusIconLocked`. |
| `scripts/icon/make-icon.swift` (yeni) | Uygulama ve menü çubuğu ikonlarını PNG olarak çizer. |
| `app/QuickVault/Panel/SearchModel.swift` | Öneriler, tembel değer okuma, ayrıntı, overlay durumu. |
| `app/QuickVault/Panel/PanelActions.swift` (yeni) | `PanelAction` listesi ve kısayol sayfası girdileri (modelden ayrılan saf mantık). |
| `app/QuickVault/Panel/SearchView.swift` | Çubuk, liste, durumların yerleşimi, boy bildirimi. |
| `app/QuickVault/Panel/ResultRowView.swift` | Renkli ikonlu satır, satır ipucu. |
| `app/QuickVault/Panel/DetailView.swift` | Ayrıntı ekranı, alan kartları, TOTP halkası. |
| `app/QuickVault/Panel/ActionMenuView.swift` (yeni) | `⌘K` menüsü. |
| `app/QuickVault/Panel/ShortcutSheetView.swift` (yeni, `FooterHintsView.swift` yerine) | Kısayol sayfası. |
| `app/QuickVault/Panel/EmptyStateView.swift` (yeni) | Hesap yok, sonuç yok. |
| `app/QuickVault/Panel/PanelUnlockView.swift` (yeni) | Panelde kilit açma ekranı. |
| `app/QuickVault/Panel/SearchPanel.swift`, `PanelController.swift` | Değişken boy, yeni kısayollar. |
| `Accounts/UnlockWindow.swift`, `Accounts/LoginWindow.swift`, `Settings/SettingsWindow.swift`, `MenuBar/StatusItemController.swift`, `Actions/LargeTypeWindow.swift`, `Actions/RepromptPrompt.swift`, `Fill/FillConfirmPrompt.swift` | Yeni tema. |

---

### Task 1: Tema ve renkler

**Files:**
- Create: `app/QuickVault/Theme/Theme.swift`, `app/QuickVault/Assets.xcassets/` (`Contents.json`, renk setleri, `AccentColor.colorset`)
- Modify: `app/project.yml` (QuickVault hedefi `settings.base`)
- Test: `app/QuickVaultTests/ThemeTests.swift`

**Interfaces:**
- Produces: `enum Theme` içinde `static let brand, brandDeep, brandSoft, surface, surfaceRaised, border, textPrimary, textSecondary, success, warning, danger: Color` (her biri `Color("Brand")` gibi asset adıyla). `enum Theme.Radius { static let panel: CGFloat = 14, card: CGFloat = 8, button: CGFloat = 7 }`. `enum Theme.Space { xs = 4, s = 6, m = 8, l = 12, xl = 16, xxl = 20, xxxl = 24 }` (`CGFloat` sabitleri). `extension ItemKind { var tint: Color }`. `struct PrimaryButtonStyle: ButtonStyle`. `extension View { func cardBackground(selected: Bool = false) -> some View }`.
- Asset adları: `Brand`, `BrandDeep`, `BrandSoft`, `Surface`, `SurfaceRaised`, `Border`, `TextPrimary`, `TextSecondary`, `Success`, `Warning`, `Danger`, `KindIdentity`, `KindSSH`, `KindOther`, `AccentColor` (= `Brand` değerleri).

- [ ] **Step 1: Failing test yaz**

```swift
@MainActor final class ThemeTests: XCTestCase {
    func testEveryThemeColorLoadsInLightAndDark() {
        for name in Theme.assetNames {
            for appearance in [NSAppearance.Name.aqua, .darkAqua] {
                let color = NSAppearance(named: appearance)!.performAsCurrentDrawingAppearance {
                    NSColor(named: name)?.usingColorSpace(.sRGB)
                }
                XCTAssertNotNil(color, "\(name) \(appearance.rawValue)")
            }
        }
    }
    func testWhiteTextOnBrandMeetsAA() {
        XCTAssertGreaterThanOrEqual(Theme.contrastRatio(.white, NSColor(named: "Brand")!, appearance: .aqua), 4.5)
    }
    func testSecondaryTextOnSurfaceMeetsAA() {
        for a in [NSAppearance.Name.aqua, .darkAqua] {
            XCTAssertGreaterThanOrEqual(
                Theme.contrastRatio(NSColor(named: "TextSecondary")!, NSColor(named: "Surface")!, appearance: a), 4.5)
        }
    }
    func testKindTintsAreDistinct() {
        let kinds: [ItemKind] = [.login, .card, .secureNote, .identity, .sshKey, .other]
        XCTAssertEqual(Set(kinds.map(\.tintAssetName)).count, kinds.count)
    }
}
```

`performAsCurrentDrawingAppearance` sonuç döndürmez: testte bir yerel değişkene yaz. `Theme.contrastRatio(_:_:appearance:) -> Double` WCAG göreli parlaklık formülünü kullanır. `ItemKind.tintAssetName: String` (`login` → `Brand`, `card` → `Success`, `secureNote` → `Warning`, `identity` → `KindIdentity`, `sshKey` → `KindSSH`, `other` → `KindOther`).

- [ ] **Step 2: Testi çalıştır, derleme hatası ile FAIL gör.**
- [ ] **Step 3: Asset catalog'u ve `Theme.swift`'i yaz.** Renk setleri sRGB, "Any" ve "Dark" görünümlü. `project.yml` QuickVault ayarlarına `ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME: AccentColor` ekle. Asset catalog `QuickVault/` kaynak yolunun içinde, ek kaynak satırı gerekmez.
- [ ] **Step 4: Test komutunu çalıştır.** Beklenen: yeni 4 test ve eski 295 test PASS. `TextSecondary` dark değeri 4.5'i geçmezse değeri açar ve spec tablosunun yanına bir not düşer.
- [ ] **Step 5: Commit** `feat(app): add the theme colors and sizes`

---

### Task 2: Uygulama ikonu ve menü çubuğu ikonu

**Files:**
- Create: `scripts/icon/make-icon.swift`, `app/QuickVault/Assets.xcassets/AppIcon.appiconset/`, `StatusIcon.imageset/`, `StatusIconLocked.imageset/`
- Modify: `app/project.yml` (`ASSETCATALOG_COMPILER_APPICON_NAME: AppIcon`), `app/QuickVault/MenuBar/StatusItemController.swift:22,198-206`
- Test: `app/QuickVaultTests/StatusMenuTests.swift` (`testIconShowsUnlockedWhenAnyAccountOpen` güncellenir), `ThemeTests.swift`

**Interfaces:**
- Produces: `StatusItemController.iconName: String` (`iconSymbolName` yerine). Değerler `StatusItemController.unlockedIcon = "StatusIcon"`, `lockedIcon = "StatusIconLocked"`.

- [ ] **Step 1: Testleri yaz.** `ThemeTests.testStatusIconsAreTemplates`: `NSImage(named: "StatusIcon")?.isTemplate == true` ve aynısı `StatusIconLocked` için. `ThemeTests.testAppIconIsInBundle`: `Bundle.main.object(forInfoDictionaryKey: "CFBundleIconName") as? String == "AppIcon"`. `StatusMenuTests.testIconShowsUnlockedWhenAnyAccountOpen` artık `iconName` değerlerini karşılaştırır (`// Plan 6:` yorumu).
- [ ] **Step 2: Testi çalıştır, FAIL gör.**
- [ ] **Step 3: `scripts/icon/make-icon.swift` yaz.** `swift scripts/icon/make-icon.swift app/QuickVault/Assets.xcassets` ile çalışır. Çizim (1024 tuvalde): yuvarlak kare (macOS ikon ızgarası, 824 kenar, 185 yarıçap, ortada), degrade #2F6FE4 → #0E3781 yukarıdan aşağı. beyaz büyüteç halkası merkez (440, 440), yarıçap 220, çizgi 80. sap (595, 595) → (790, 790), çizgi 96, yuvarlak uç. halkanın içinde şimşek çokgeni (beyaz dolgu, halkanın %55'i kadar). Boyutlar 16, 32, 128, 256, 512 pt, 1x ve 2x, `Contents.json` ile. Menü çubuğu: aynı büyüteç ve şimşek, siyah, saydam zemin, 18 pt 1x ve 2x, `template-rendering-intent: template`. Kilitli sürüm: aynı çizim ve sağ altta küçük bir kilit, halkanın çizgisi %50 opaklık. Üretilen PNG'ler repoya girer.
- [ ] **Step 4: `StatusItemController`'ı `NSImage(named:)` ile güncelle.** Erişilebilirlik açıklaması aynı kalır.
- [ ] **Step 5: Test komutunu çalıştır, PASS gör.** `scripts/build-app.sh` ile derle ve Finder'da ikonu gözle kontrol et.
- [ ] **Step 6: Commit** `feat(app): add the app icon and the menu bar icon`

---

### Task 3: Model: öneriler, ayrıntı ve tembel değer okuma

**Files:**
- Modify: `app/QuickVault/Panel/SearchModel.swift` (`runSearch` 346-374, `select` 412-436, `focusDetail`/`focusList` 511-519, `handle` 578-604, `PanelShortcut` 24-58)
- Test: `app/QuickVaultTests/SearchModelTests.swift`

**Interfaces:**
- Produces: `static let suggestionLimit = 3`. `var isDetailOpen: Bool { focus == .detail }`. `func openDetail(reveal: FieldKey? = nil)`. `func closeDetail()`. `PanelShortcut` yeni durumları `.showDetails` (⌘I), `.actions` (⌘K), `.shortcuts` (⌘/), `.unlock` (⌘U). `focusDetail()` ve `focusList()` adları kalır, `openDetail()` ve `closeDetail()` onları çağırır.

Davranış:
- Sorgu boşken `rows` = `vault.search("")` sonucunun `contextMatch == true` olanlarından ilk 3'ü. Eşleşme yoksa `rows` boş.
- `select` sadece `vault.item` yükler. `loadPlainValues()` ve `reloadTOTP()` sadece `openDetail` içinde çalışır. `closeDetail` → `clearValues()` ve `focus = .list`.
- `openDetail` alan listesi boşsa da açılır (ayrıntı başlığı ve "No fields" gösterilir). Bu, `focusDetail()`'ın boş alan koruması ile çelişir: koruma kalkar.
- `⌘R` listede: `openDetail(reveal: primaryField?.field)`. Ayrıntıda: bugünkü gibi seçili alan.
- `performDefaultAction` ve `defaultCopyField` aynı kalır (spec 9.8). `defaultCopyField` nil ise `openDetail()`.
- `reloadTOTP` guard'ı `isDetailOpen` şartını da alır.

- [ ] **Step 1: Failing testleri yaz**

```swift
func testEmptyQueryShowsOnlyThreeSuggestions() {
    // rows: 5 contextMatch, 2 not → model.rows == ilk 3 contextMatch
}
func testEmptyQueryWithoutContextMatchShowsNoRows() { /* model.rows.isEmpty */ }
func testTypingShowsAllResults() { /* query "git" → 50 satıra kadar, contextMatch filtresi yok */ }
func testSelectionDoesNotReadValues() {
    // select(1) → vault.revealCalls.isEmpty, vault.totpCalls.isEmpty, model.plainValues.isEmpty
}
func testOpenDetailReadsPlainValuesAndTotp() { /* openDetail() → plainValues[.username] == "user", totp == .code */ }
func testCloseDetailClearsValuesAndStopsTotp() { /* closeDetail() → plainValues.isEmpty, revealed.isEmpty, totp == .none */ }
func testCommandRInListOpensDetailAndRevealsPrimary() { /* handle(.toggleReveal) → isDetailOpen, onToggleReveal(item, .password) */ }
func testEnterOnNoteOpensDetail() { /* kind .secureNote → performDefaultAction() → isDetailOpen, onCopy çağrılmadı */ }
func testRepromptItemDetailKeepsTotpMasked() { /* reprompt + totp → openDetail() → totp == .needsReprompt */ }
func testLockWhileDetailOpenClearsValues() { /* openDetail(), sonra hesabı kilitle → plainValues.isEmpty, state == .allLocked */ }
func testLatePageURLDoesNotReplaceTypedResults() { /* query "git", sonra pageURLDidLoad → rows "git" sonuçları */ }
func testNewShortcutMapping() {
    XCTAssertEqual(PanelShortcut(characters: "i", modifiers: .command), .showDetails)
    XCTAssertEqual(PanelShortcut(characters: "k", modifiers: .command), .actions)
    XCTAssertEqual(PanelShortcut(characters: "/", modifiers: .command), .shortcuts)
    XCTAssertEqual(PanelShortcut(characters: "u", modifiers: .command), .unlock)
}
```

`FakeVault` sayaçları yoksa ekle: `revealCalls: [(ItemRef, FieldKey, RevealPurpose)]`, `totpCalls: [ItemRef]`. Yorumlardaki adımları gerçek kurulum ve assert'lerle yaz (diğer testlerdeki `makeModel` ve `Self.row` yardımcıları).

- [ ] **Step 2: Mevcut testleri güncelle.** `testEmptyQueryShowsCoreOrder` → satırlara `contextMatch: true` ver. `testPlainFieldsShowValues`, `testPlainRevealErrorShowsDashAndKeepsOthers`, `testHideClearsPlainValues`, `testTotpPollsOnlyWhileShown`, `testTotpRepromptStopsPolling`, `testSelectionLoadsDetail` önce `openDetail()` çağırır. Her biri `// Plan 6: values load only in the open detail.` yorumunu alır. `Self.row` yardımcısına `contextMatch: Bool = false` parametresi ekle.
- [ ] **Step 3: Testleri çalıştır, yenilerin FAIL ettiğini gör.**
- [ ] **Step 4: Modeli değiştir.**
- [ ] **Step 5: Test komutunu çalıştır, PASS gör.**
- [ ] **Step 6: Commit** `feat(app): load item values only in the open detail`

---

### Task 4: Eylem listesi, satır ipucu ve kısayol sayfası (model)

**Files:**
- Create: `app/QuickVault/Panel/PanelActions.swift`
- Modify: `app/QuickVault/Panel/SearchModel.swift` (`footerHints` 665-716 kaldırılır)
- Delete: `app/QuickVault/Panel/FooterHintsView.swift`
- Test: `app/QuickVaultTests/PanelActionsTests.swift`, `SearchModelTests.swift` (`testFooterShowsFillHints` → `testRowHintInFillModeSaysFill`)

**Interfaces:**
- Consumes: Task 3 `openDetail`, `PanelShortcut`.
- Produces:

```swift
enum PanelOverlay: Equatable { case none, actions, shortcuts }
struct PanelAction: Equatable, Identifiable {
    enum Kind: Equatable { case fill, fillAndSubmit, fillTOTP, copyDefault, copyPrimary, copyUsername, copyTOTP, showDetails, largeType, openURL }
    let kind: Kind
    let title: String      // "Fill", "Copy password", "Show details" ...
    let keys: String       // "↩", "⌘↩", "⌥↩", "⌘C", "⇧⌘C", "⌥⌘C", "⌘I", "⌘L", "⌘O"
    var id: Kind { kind }
}
struct ShortcutEntry: Equatable, Identifiable { let keys: String; let title: String; var id: String { keys } }
```

SearchModel ekleri: `@Published private(set) var overlay: PanelOverlay = .none`. `@Published private(set) var actionSelection = 0`. `var actions: [PanelAction]` (seçili öğe ve doldurma moduna göre, spec 7.2 tablosunun sırası). `var rowHint: String?` (ilk eylemin `"\(keys) \(title)"` hali, örn. "↩ Copy password", "↩ Fill", "↩ Show details"). `func showActions()`, `func showShortcuts()`, `func closeOverlay()`, `func performAction(_ kind: PanelAction.Kind)`. `static let shortcutEntries: [ShortcutEntry]` (spec 7.2 tablosu ve `⌘K Actions`, `⌘/ Shortcuts`, `⌘U Unlock accounts`, `esc Back or close`).

Davranış: `overlay == .actions` iken `moveUp/moveDown` `actionSelection`'ı değiştirir, `performDefaultAction` seçili eylemi yapar. `query` değişince ve `closeDetail`/kilitlenmede `overlay = .none`. Esc sırası (`PanelController` Task 6'da kullanır): `func handleEscape() -> Bool` → overlay açıksa kapatır, ayrıntı açıksa kapatır, yoksa `false` (panel kapanır).

- [ ] **Step 1: Testleri yaz.** `testLoginActionsWithoutTarget` (sıra: copyDefault "Copy password" ↩, copyPrimary ⌘C, copyUsername, copyTOTP (totp varsa), showDetails, largeType, openURL (uri varsa)). `testLoginActionsWithTarget` (fill ↩, fillAndSubmit, fillTOTP önde). `testNoteActionsStartWithShowDetails`. `testRowHintInFillModeSaysFill` (`rowHint == "↩ Fill"`). `testActionMenuArrowsAndEnter` (showActions, moveDown, performDefaultAction → ikinci eylemin kancası çağrıldı, overlay == .none). `testEscapeClosesOverlayThenDetailThenPanel`. `testTypingClosesOverlay`. `testLockWhileActionsOpenClosesMenu`. `testShortcutEntriesCoverEveryPanelShortcut` (her `PanelShortcut` durumunun tuşu `shortcutEntries` içinde).
- [ ] **Step 2: FAIL gör.**
- [ ] **Step 3: Yaz.** `actions` mevcut `canFill`, `defaultCopyField`, `primaryField`, `detail.row.hasTotp`, `detail.uris` bilgilerini kullanır.
- [ ] **Step 4: PASS gör.**
- [ ] **Step 5: Commit** `feat(app): add the action menu and shortcut list to the panel model`

---

### Task 5: Panelde kilit açma (model)

**Files:**
- Modify: `app/QuickVault/Panel/SearchModel.swift`, `app/QuickVault/App/AppDelegate.swift:48-52`
- Test: `app/QuickVaultTests/SearchModelTests.swift`

**Interfaces:**
- Consumes: `UnlockModel.init(appState:touchID:account:notice:)`, `UnlockModel.onUnlocked`, `onSessionExpired`, `onRemoveAndAddAgain`, `close()`.
- Produces: `var makeUnlockModel: ((AccountView?) -> UnlockModel)?` (AppDelegate verir: `UnlockModel(appState: state, touchID: biometric, account: $0)` ve `onSessionExpired`/`onRemoveAndAddAgain` için `AccountWindows` kancaları). `@Published private(set) var unlock: UnlockModel?`. `func showUnlock()`. `func closeUnlock()`.

Davranış: `state` `.allLocked` olunca ve panel görünürken `unlock` kurulur (ilk kilitli hesap). `makeUnlockModel` nil ise (testler, eski yol) bugünkü `onUnlockRequested` davranışı kalır. `⌘U` ve kilit etiketi `.ready` durumunda `showUnlock()` çağırır. `onUnlocked` → `closeUnlock()`, `refresh()`, odak arama alanına (`PanelController`, Task 6). `panelDidHide` → `closeUnlock()` (parola alanı boşalır). `handleEscape` sırasına kilit ekranı eklenir: `.ready` durumunda kilit ekranı açıksa kapanır.

- [ ] **Step 1: Testleri yaz.** `testAllLockedBuildsInlineUnlock` (`FakeTouchID` ile `makeUnlockModel` ver, panelDidShow → `unlock != nil`). `testInlineUnlockSuccessReturnsToSearch` (`unlock?.onUnlocked("a1")` ve hesabı aç → `unlock == nil`, `state == .ready`). `testCommandUOpensUnlockForLockedAccount`. `testHideClosesInlineUnlock`. `testWithoutFactoryEnterStillOpensUnlockWindow` (mevcut `testAllLockedShowsUnlockRow` davranışı).
- [ ] **Step 2: FAIL gör.** **Step 3: Yaz.** **Step 4: PASS gör.**
- [ ] **Step 5: Commit** `feat(app): unlock inside the panel when every account is locked`

---

### Task 6: Panel görünümleri ve değişken boy

**Files:**
- Modify: `SearchView.swift`, `ResultRowView.swift`, `DetailView.swift`, `SearchPanel.swift` (`size`, `frame(on:)`), `PanelController.swift` (Esc, kısayollar, boy)
- Create: `ActionMenuView.swift`, `ShortcutSheetView.swift`, `EmptyStateView.swift`, `PanelUnlockView.swift`
- Test: `PanelControllerTests.swift`

**Interfaces:**
- Consumes: Task 1 `Theme`, Task 3-5 model API'si.
- Produces: `SearchPanel.width: CGFloat = 640`. `static func frame(on screen: NSScreen, contentHeight: CGFloat) -> NSRect` (üst kenar `screen.frame.maxY - height * topOffsetFraction`, x ortada). `PanelController.contentHeightDidChange(_ height: CGFloat)`.

Yerleşim (spec 7.2): çubuk 56 pt (büyüteç `Theme.brand` 22 pt kare, 20 pt arama metni, sağda kilit etiketi ve `?` düğmesi). satır 44 pt (28 pt renkli ikon, ad 13 pt semibold, alt başlık 11.5 pt, seçili satır `Theme.brand` zemin ve beyaz metin, sağda `rowHint`). "Suggested" bölüm başlığı sorgu boşken. liste boyu `min(rows, 8) * 44 + 12`. Ayrıntı ve kısayol sayfası sabit 360 pt içerik. Kilit ve hesap yok ekranları 260 pt. `Theme.Radius.panel` köşe, mavi tonlu gölge, 1 px `Theme.brand.opacity(0.18)` kenar. Bildirim panelin altında kapsül. Kopyalama sonrası satır ipucu 1.2 s "✓ Copied" olur. Boy değişimi `withAnimation(.easeOut(duration: 0.15))`, `accessibilityReduceMotion` açıksa animasyonsuz. İçerik boyunu `GeometryReader` + `PreferenceKey` ile ölç ve `PanelController.contentHeightDidChange`'e ver.

- [ ] **Step 1: Testleri yaz.** `testFrameKeepsTopEdgeForAnyHeight` (`frame(on:contentHeight: 56)` ve `(…, 420)` aynı `maxY`, genişlik 640). `testContentHeightChangeResizesPanelKeepingTop` (panel göster, `contentHeightDidChange(300)` → `panel.frame.height == 300`, `maxY` aynı). `testCommandKShowsActions`, `testCommandSlashShowsShortcuts`, `testEscapeClosesDetailBeforePanel` (`panel.onShortcut` ve `cancelOperation` yoluyla). `testPanelStyleAndPlacement` yeni genişliğe göre güncellenir (`// Plan 6:`).
- [ ] **Step 2: FAIL gör.**
- [ ] **Step 3: Görünümleri yaz.** VoiceOver: satır etiketleri bugünkü gibi. eylem menüsü `accessibilityLabel("Actions")` ve her öğe buton. kısayol sayfası liste. kilit ekranı alanları etiketli. `SearchField` (NSViewRepresentable) davranışı kalır, `→` sadece metin sonunda `openDetail()`.
- [ ] **Step 4: PASS gör.**
- [ ] **Step 5: Ekran görüntüsü al.** Uygulamayı `scripts/build-app.sh` ile derle, Task 10'daki test kasası ile panelin boş, öneri, sonuç, ayrıntı, eylem menüsü, kısayol, kilit ve hesap yok durumlarını açık ve koyu modda `screencapture -l <windowid>` ile `build/screenshots/` altına kaydet (git'e girmez). Uzun ad ve uzun e-posta ile bir satırı kontrol et.
- [ ] **Step 6: Commit** `feat(app): redesign the search panel`

---

### Task 7: Kilit açma ve giriş pencereleri

**Files:**
- Modify: `app/QuickVault/Accounts/UnlockWindow.swift`, `app/QuickVault/Accounts/LoginWindow.swift`, `app/QuickVault/Accounts/LoginModel.swift` (sadece adım bilgisi)
- Create: `app/QuickVault/Theme/HeroHeader.swift`
- Test: `app/QuickVaultTests/LoginModelTests.swift`

**Interfaces:**
- Produces: `struct HeroHeader: View { let title: String. let subtitle: String?. let step: (current: Int, total: Int)? }` (degrade `Theme.brand` → `Theme.brandDeep`, uygulama ikonu 44 pt, adım çubuğu). `LoginModel.stepIndex: (current: Int, total: Int)?` mevcut adım durumundan türetilir (sunucu ve e-posta 1, ana parola 2, iki adımlı giriş 3. iki adımlı giriş gerekmezse toplam 2. SSO ve API anahtarı akışları `nil`).

- [ ] **Step 1: Test yaz.** `testStepIndexFollowsLoginSteps`: başlangıç `(1, 2)`, iki adımlı giriş istenince `(3, 3)`, SSO yolunda `nil`. Mevcut `LoginModel` durum adlarını kullan.
- [ ] **Step 2: FAIL gör.** **Step 3: Yaz.** Sunucu seçimi `Picker(.segmented)`. Ana düğme `PrimaryButtonStyle`. `UnlockView` aynı başlık bileşenini alır (adım yok). `PanelUnlockView` (Task 6) ile ortak alt görünüm varsa `Theme/` altında paylaşılır.
- [ ] **Step 4: PASS gör ve iki pencerenin ekran görüntüsünü al (açık ve koyu).**
- [ ] **Step 5: Commit** `feat(app): restyle the sign-in and unlock windows`

---

### Task 8: Ayarlar ve menü çubuğu menüsü

**Files:**
- Modify: `app/QuickVault/Settings/SettingsWindow.swift`, `app/QuickVault/MenuBar/StatusItemController.swift`
- Test: `app/QuickVaultTests/StatusMenuTests.swift`

**Interfaces:**
- Produces: `StatusItemController.accountRowImage(unlocked: Bool) -> NSImage` (8 pt daire, `success` veya `warning`, `accessibilityDescription` "Unlocked"/"Locked").

- [ ] **Step 1: Testleri yaz/güncelle.** `testMenuOrderMatchesDesign`: başlıklar sırası "Search Vault", ayırıcı, "Accounts" (devre dışı başlık), hesap satırları, "Add Account…", ayırıcı, "Sync Now", "Lock All", ayırıcı, "Settings…", "Check for Updates…", "Quit QuickVault". `testMenuListsAccountsWithLockState` satır görüntüsünün `accessibilityDescription` değerini de kontrol eder. Son eşitleme zamanı: `AppState` bu bilgiyi tutmuyorsa satır eklenmez (spec 7.6), test yok.
- [ ] **Step 2: FAIL gör.** **Step 3: Yaz.** Ayarlar: `TabView` sekme ikonları renkli kare içinde (`gearshape` gri, `lock` `Theme.brand`, `person.2` `KindIdentity`), içerik `Form { … }.formStyle(.grouped)`, Accounts satırında nokta ve metin. Pencere boyu içeriğe göre, en az 520 pt genişlik.
- [ ] **Step 4: PASS gör, ayarlar ve menünün ekran görüntüsünü al.**
- [ ] **Step 5: Commit** `feat(app): restyle the settings window and the menu bar menu`

---

### Task 9: Büyük yazı, ana parola istemi, doldurma onayı

**Files:**
- Modify: `app/QuickVault/Actions/LargeTypeWindow.swift`, `app/QuickVault/Actions/RepromptPrompt.swift`, `app/QuickVault/Fill/FillConfirmPrompt.swift`

- [ ] **Step 1:** Üç görünümü `Theme` renkleri, `Theme.Radius`, `PrimaryButtonStyle` ile güncelle. Davranış ve metin aynı kalır.
- [ ] **Step 2:** Test komutunu çalıştır. Beklenen: PASS (davranış değişmedi, mevcut `ItemActionsTests`, `FillControllerTests`, `PanelControllerTests` kapsar).
- [ ] **Step 3:** Üç pencerenin ekran görüntüsünü al.
- [ ] **Step 4: Commit** `feat(app): restyle the large type and prompt windows`

---

### Task 10: Son doğrulama

- [ ] **Step 1:** Test komutunu çalıştır. Beklenen: `** TEST SUCCEEDED **`, test sayısı ≥ 295 + bu plandaki yeni testler. Sayıyı `xcodebuild … test 2>&1 | grep -E "Executed [0-9]+ tests"` ile oku.
- [ ] **Step 2:** `scripts/vaultwarden-up.sh` ile yerel test sunucusunu başlat. Betik test hesabını ve örnek öğeleri kurmuyorsa, betiğin çıktısındaki adımları izle. Gerçek kullanıcı kasası kullanılmaz. Uygulamaya test hesabı ile gir (test değerleri repodaki betikten veya bu oturumda üretilen değerlerden).
- [ ] **Step 3:** Ekran görüntüsü kontrol listesi (açık ve koyu mod): boş çubuk. github.com açık tarayıcıda 1–3 öneri. "git" sonuçları. ayrıntı (maskeli parola, TOTP halkası). `⌘K` menüsü. `⌘/` sayfası. sonuç yok. bütün hesaplar kilitli (panel içi kilit). hesap yok. giriş. kilit penceresi. ayarlar (3 sekme). menü çubuğu menüsü. büyük yazı. Uzun ad ve uzun e-posta. "Reduce motion" açıkken boy değişimi animasyonsuz.
- [ ] **Step 4:** `scripts/vaultwarden-down.sh`. Ekran görüntüleri `build/screenshots/` altında kalır.
- [ ] **Step 5:** Spec bölüm 2'deki 10 hedefin her birini bir ekran görüntüsü veya testle eşleştiren kısa bir not yaz: `docs/trials/2026-12-ui-refresh-trial.md`. Commit `docs: add the UI refresh trial report`.
