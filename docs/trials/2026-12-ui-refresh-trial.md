# Arayüz yenileme denemesi (Plan 6)

Tarih: 2026-12-17
Dal: `ui-refresh`
Spec: `docs/superpowers/specs/2026-12-17-ui-refresh-design.md`

## Sonuç

- `xcodebuild test`: 348 test çalıştı. 345 test geçti, 0 test başarısız. 3 görüntü testi `QV_SNAPSHOT_DIR` olmadan atlanır.
- Plan 6 öncesi test sayısı 295. Yeni testler: 50.
- Ekran görüntüleri açık ve koyu modda alındı (`build/screenshots/`, git'e girmez).

## Ekran görüntüsü yöntemi

Görüntüler `SnapshotTests` testinden gelir. Test, uygulamanın gerçek panelini ve pencerelerini test uygulamasının içinde ekranda açar. Veriler sahtedir (`FakeVault`).

Neden: kullanıcının kendi QuickVault uygulaması gerçek kasa ile çalışıyor. Geliştirme derlemesi aynı veri klasörünü (`~/Library/Application Support/QuickVault/store`) ve aynı Keychain kayıtlarını kullanır. Test hesabı gerçek veriye karışabilirdi.

Komut:

```bash
cd app && TEST_RUNNER_QV_SNAPSHOT_DIR="$PWD/../build/screenshots" xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -destination 'platform=macOS' test -only-testing:QuickVaultTests/SnapshotTests
```

Görüntülerde görülmeyenler: sistem Touch ID penceresi, gerçek genel kısayol, gerçek eşitleme, menü çubuğu menüsü (menü `StatusMenuTests` ile denetlenir).

## Hedeflerin kanıtı (spec bölüm 2)

| Hedef | Kanıt |
|-------|-------|
| 1. Kısa panel | `01-panel-empty-*.png`, `PanelLayoutTests.testEmptyQueryWithoutSuggestionsIsOnlyTheBar` |
| 2. En fazla 3 öneri | `02-panel-suggestions-*.png`, `SearchModelDetailTests.testEmptyQueryShowsOnlyThreeSuggestions` |
| 3. Eylem menüsü | `05-panel-actions-*.png`, `PanelActionsTests` (10 test) |
| 4. Ayrıntı modalı | `04-panel-detail-*.png`, `SearchModelDetailTests.testSelectionDoesNotReadValues`, `testOpenDetailReadsPlainValuesAndTotp` |
| 5. Kısayol sayfası | `06-panel-shortcuts-*.png`, `PanelActionsTests.testShortcutEntriesCoverEveryPanelShortcut` |
| 6. Panelde kilit açma | `08-panel-locked-*.png`, `PanelUnlockTests` (7 test) |
| 7. Boş durumlar | `07-panel-no-results-*.png`, `09-panel-no-account-*.png` |
| 8. Renk ve tema | Bütün görüntüler, `ThemeTests` (karşıtlık 4.5:1 açık ve koyu) |
| 9. Diğer pencereler | `11`–`14` görüntüleri, `15-large-type.png`, `StatusMenuTests.testMenuListsAccountsWithLockState` |
| 10. Uygulama ikonu | `scripts/icon/make-icon.swift`, `ThemeTests.testAppIconIsInBundle`, `testStatusIconsAreTemplates` |

## Görüntülerden çıkan düzeltmeler

- Düz bir alanda (kullanıcı adı) "⌘R Show" ipucu gereksizdi. İpucu artık sadece gizli değerde görünür.
- Hesap yokken çubuk "Unlock to search" yazıyordu. Artık "Add an account to search" yazar.

## Açık kalanlar

- Gerçek bir Vaultwarden hesabı ile uçtan uca el denemesi yapılmadı (yukarıdaki neden).
- Pencere boyu değişimi animasyonsuz (bkz. ledger kararı).
