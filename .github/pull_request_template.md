## What this change does

<!-- One or two sentences. Link the issue: Fixes #123 -->

## How you tested it

- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace --release` (with `QV_VAULTWARDEN_URL` set)
- [ ] `xcodebuild … test` in `app/`
- [ ] I tried the change in the app

## Checks

- [ ] No decrypted vault data goes to disk.
- [ ] The change does not write to the vault on the server.
- [ ] I did not add a password, a token or a personal address to the code, the tests or the logs.
