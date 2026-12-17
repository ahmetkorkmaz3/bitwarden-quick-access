# QuickVault: Quick Access for Bitwarden on macOS

QuickVault is a Quick Access app for Bitwarden vaults on macOS. The source code is under GPL-3.0.
It is not affiliated with or endorsed by Bitwarden, Inc.

QuickVault opens a search panel with a global shortcut. You find an item, then you fill it into the front app or copy it.

## Features

1. Global shortcut. The default is ⇧⌘Space. You can change it.
2. Panel in the center of the screen. It does not take focus from the front app. Esc or a click outside closes it.
3. Fuzzy search in all item types. It searches names, user names, URIs and card holder names.
4. Suggestions by context. Logins that match the front app or the active browser site show first.
5. Fill. QuickVault types the user name, Tab, and the password into the front app. It can press Enter. It can fill the TOTP code.
6. Copy. You can copy the user name, password, TOTP code and other fields. The clipboard clears after 90 seconds.
7. Item details. The panel shows the fields of the selected item. Secret fields are masked. Custom fields show too.
8. Large type. The panel shows a password in large letters.
9. Open URL. QuickVault opens the item website in the default browser.
10. Touch ID. You unlock with Touch ID after the first unlock.
11. Keyboard. You do every action with the keyboard. The shortcuts show at the bottom of the panel.
12. Item types: login, card, identity, secure note and SSH key.
13. Organization vaults. QuickVault searches organization and collection items with your personal vault.
14. Menu bar icon. It shows the lock state, sync, settings and quit.
15. More than one account. Search covers all open accounts. Each result shows its account. Each account locks and unlocks alone.

The vault locks after 15 minutes by default.

## Install

Requirements: macOS 14 or later. QuickVault runs on Apple Silicon and Intel.

Note: The repository is private today. The downloads and the Homebrew tap work after the repository is public. Until then, only people with access can use them.

### DMG

1. Open the latest release on GitHub.
2. Download `QuickVault-<version>.dmg`.
3. Open the DMG.
4. Drag QuickVault to the Applications folder.

### Homebrew

1. Add the tap:

   ```
   brew tap ahmetkorkmaz3/quickvault https://github.com/ahmetkorkmaz3/bitwarden-quick-access
   ```

2. Install the app:

   ```
   brew install --cask quickvault
   ```

## First start

The project has no Apple Developer account. A self-signed certificate signs the app. Apple does not notarize it.
macOS blocks the app at the first start.

1. Open QuickVault. macOS shows a block message.
2. Open System Settings, then Privacy & Security.
3. Click "Open Anyway" next to the QuickVault message.
4. Open QuickVault again.

Fill needs the Accessibility permission.

1. Open System Settings, then Privacy & Security, then Accessibility.
2. Turn on QuickVault.

QuickVault does not ask for the Automation permission. It reads the browser address with Accessibility.

## Update

QuickVault uses Sparkle 2 for updates. Use the menu item "Check for Updates…". Or turn on the setting "Check for updates automatically".
Each update has an EdDSA signature. QuickVault rejects an update with a wrong signature.
With Homebrew, you can also run `brew upgrade --cask quickvault`.
After each `brew upgrade --cask quickvault`, macOS shows the Gatekeeper block again. Click "Open Anyway" again. Sparkle updates do not need this.

## Match an item to an app

QuickVault matches a login to a macOS app by bundle id. Add a login URI in this form:

```
macapp://<bundle id>
```

An example is `macapp://com.apple.Safari`. The form `iosapp://<bundle id>` works too.
This rule is from QuickVault. Bitwarden does not define it.
If no URI matches, QuickVault suggests an item with a name that matches the app name.

## Privacy

- QuickVault has no telemetry.
- QuickVault does not change your vault. It reads your vault.
- QuickVault does not write decrypted data to disk.
- The update check connects only to GitHub. QuickVault does not send a system profile.
- App data is in `~/Library/Application Support/QuickVault`.

## Build from source

You need Rust stable with the two Apple targets, Xcode 27 and XcodeGen.

1. Clone the repository.
2. Run `scripts/build-app.sh`. You can add a version and a build number: `scripts/build-app.sh VERSION BUILD`.

The script signs the app with "QuickVault Self-Signed" if that identity exists. Otherwise it signs ad hoc.
To make a release, read `docs/RELEASING.md`.

## Security

To report a vulnerability, read `SECURITY.md`.

## License

QuickVault uses the GPL-3.0 license. See `LICENSE`.
