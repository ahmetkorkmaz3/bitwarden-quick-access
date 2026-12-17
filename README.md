# QuickVault: Quick Access for Bitwarden on macOS

[![CI](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/actions/workflows/ci.yml/badge.svg)](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ahmetkorkmaz3/bitwarden-quick-access)](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

Press ⇧⌘Space, find an item, then fill it into the front app or copy it.

![QuickVault demo](docs/media/quickvault-demo.gif)

[Watch the video (MP4)](docs/media/quickvault-demo.mp4). The demo uses fake data.

QuickVault is not affiliated with or endorsed by Bitwarden, Inc.

## Features

- Search panel with a global shortcut. It does not take focus from the front app.
- Suggestions for the front app and the active browser site.
- Fill the username, the password and the TOTP code.
- Copy fields. The clipboard clears after 90 seconds.
- Touch ID unlock and more than one account.
- bitwarden.com, bitwarden.eu, self-hosted servers and Vaultwarden.
- Every action works with the keyboard.

## Install

Requirements: macOS 14 or later, Apple Silicon or Intel.

```
brew install --cask ahmetkorkmaz3/tap/quickvault
```

Or download the DMG from the [latest release](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/releases/latest).

Apple does not notarize the app. At the first start, open System Settings, then Privacy & Security, and click "Open Anyway".
Fill needs the Accessibility permission.

## Documentation

Read the [wiki](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/wiki):

- [Installation](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/wiki/Installation)
- [Sign-in](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/wiki/Sign-in)
- [Keyboard shortcuts](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/wiki/Keyboard-Shortcuts)
- [Troubleshooting](https://github.com/ahmetkorkmaz3/bitwarden-quick-access/wiki/Troubleshooting)

## Privacy

No telemetry. QuickVault reads your vault and does not change it. It does not write decrypted data to disk.

## Contributing and security

- Read [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request.
- To report a vulnerability, read [SECURITY.md](SECURITY.md).

## License

GPL-3.0. See [LICENSE](LICENSE).
