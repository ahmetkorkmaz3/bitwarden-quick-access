# Contributing to QuickVault

Thank you for your help. Read this file before you open an issue or a pull request.

## Report a problem

- Use the bug report form on the Issues tab.
- Do not paste passwords, item names, site addresses or email addresses.
- To report a security problem, read `SECURITY.md`. Do not open a public issue for it.

## Before you start a change

Open an issue first for a large change. Describe the problem and your plan.
A small fix can go directly to a pull request.

## Set up the project

You need these tools:

1. Xcode 27 in `/Applications`.
2. Rust with the two Apple targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.
3. XcodeGen: `brew install xcodegen`.
4. Docker, for the Vaultwarden integration tests.

## Run the checks

CI runs these checks. Run them on your Mac before you open a pull request.

1. Lint the Rust code:

   ```
   cargo clippy --workspace --all-targets -- -D warnings
   ```

2. Start a local Vaultwarden for the integration tests:

   ```
   scripts/vaultwarden-up.sh
   ```

3. Run the Rust tests:

   ```
   QV_VAULTWARDEN_URL=http://127.0.0.1:8099 cargo test --workspace --release
   ```

4. Build the core library for the app:

   ```
   scripts/build-core.sh release
   ```

5. Run the app tests:

   ```
   cd app && xcodegen generate && xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -destination 'platform=macOS' test
   ```

6. Stop Vaultwarden: `scripts/vaultwarden-down.sh`.

The Rust tests that need Vaultwarden skip when `QV_VAULTWARDEN_URL` is not set.

## Pull requests

- Keep one change in one pull request.
- Add a test for a bug fix or a new behavior.
- Write commit messages in the form `type(scope): summary`. Examples: `feat(app): …`, `fix(core): …`, `docs: …`.
- Write the documentation and the user-facing text in short, simple sentences.

## Rules for the code

- QuickVault never writes decrypted vault data to disk.
- QuickVault never changes the vault on the server.
- QuickVault sends no telemetry.

A pull request that breaks one of these rules cannot be merged.

## License

QuickVault uses the GPL-3.0 license. You agree that your contribution uses the same license.
