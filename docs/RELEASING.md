# Release runbook

This runbook is for the maintainer. Do each step in order.

## One-time setup

### Turn on private vulnerability reporting

1. Open the repository settings on GitHub.
2. Open "Code security".
3. Turn on "Private vulnerability reporting".

### Set up the self-hosted runner

The macOS jobs run on your Mac. The GitHub macOS image has no Xcode 27.
The jobs use the labels `self-hosted`, `macOS`, and `quickvault`.

Prerequisites:

1. Install Xcode 27 in `/Applications`. Open it once, or run `xcodebuild -runFirstLaunch`.
2. Run `brew install xcodegen openssl@3 actionlint gh`.
3. Install rustup. Add the two Apple targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.

The command `rustup show` reads `rust-toolchain.toml`. It can install the toolchain and the targets into `~/.rustup` on your Mac.

Steps:

1. Open the repository settings on GitHub. Open "Actions", then "Runners".
2. Click "New self-hosted runner". Choose "macOS" and the architecture of your Mac.
3. Run the download commands that GitHub shows.
4. Open a terminal where `command -v xcodegen rustup cargo gh` finds all four tools.
5. Run the `./config.sh` command that GitHub shows in that terminal. It saves the PATH of the terminal in the file `.path`.
6. Enter `quickvault` when `config.sh` asks for labels.
7. Make sure that `.path` has `/opt/homebrew/bin` and `/opt/homebrew/opt/rustup/bin`.
8. Run `./run.sh` in a terminal to start the runner.
9. Or run `./svc.sh install` and then `./svc.sh start`. The runner then runs in the background.

After you change the PATH, run `./env.sh`. Then run `./svc.sh stop` and `./svc.sh start`.

Security notes:

- The runner runs jobs as your user account. A job can read the files of that account.
- Keep the repository private.
- Keep "Run workflows from fork pull requests" off.
- A fork pull request runs the workflow file of that pull request. The `if:` line in `ci.yml` is not a safe limit.
- Before you make the repository public, open "Settings", "Actions", "General". Set "Require approval for all external contributors".
- After that, read every change under `.github/` and `scripts/` before you approve a run.
- Give write access only to people that you trust with your user account.
- All jobs share one workspace. A job on a branch can leave a file in `.git/hooks`. The jobs remove these files at the start.
- Stop the runner when you do not need it.
- The workflows never change your keychain search list. They never use `sudo`. They never run `brew install`. They do not write your global git config.

After the first release run, do this check one time:

1. Run `security list-keychains -d user` before the run. Save the output.
2. Run it again after the run.
3. Make sure that the two lists are the same.

### Make the signing certificate

1. Choose a folder outside the repository. Example: `~/quickvault-secrets`.
2. Run `scripts/signing/make-cert.sh ~/quickvault-secrets`.
3. Enter a p12 password when the script asks.
4. Enter the same password again.
5. Allow the keychain prompt if it shows.
6. Find the file `quickvault-signing.p12` in the folder.

The script stops if a certificate named "QuickVault Self-Signed" exists.
Do not make a second certificate. A second certificate breaks the app signature.

### Make the Sparkle key

1. Download the Sparkle 2.11.0 release archive from the official Sparkle releases page.
2. Unpack the archive in an empty folder.
3. Run `bin/generate_keys` from the unpacked folder.
4. Copy the public key that the tool prints.
5. Open `app/project.yml`.
6. Paste the public key as the value of `QV_SPARKLE_PUBLIC_KEY`.
7. Commit the change to `app/project.yml`.
8. Run `bin/generate_keys -x ~/quickvault-secrets/sparkle-private-key`.

The tool keeps the private key in your login keychain. Step 8 exports a copy.

### Save the certificate hash in the repository

The release workflow compares the certificate of each build with a saved hash.
The first release needs this file.

1. Run `scripts/build-app.sh`. The app is signed with your local certificate.
2. Run `scripts/signing/leaf-hash.sh build/QuickVault.app`.
3. Copy the 40 characters that the script prints.
4. Write them as one line in `scripts/signing/expected-leaf.txt`.
5. Commit `scripts/signing/expected-leaf.txt` to `main`.

If you make a new certificate, update this file. The command `codesign -d -r- build/QuickVault.app` shows the same hash in `certificate leaf = H"..."`.

### Make the release environment and set the three secrets

The secrets are environment secrets. Only a tag that matches `v*.*.*` can use them.
Do not make repository secrets. The workflow does not use them.

1. Open the repository settings on GitHub. Open "Environments".
2. Make an environment with the name `release`.
3. In "Deployment branches and tags", choose "Selected branches and tags".
4. Add a tag rule with the pattern `v*.*.*`.
5. Run `base64 -i ~/quickvault-secrets/quickvault-signing.p12 | gh secret set QV_SIGNING_P12_BASE64 --env release`.
6. Run `gh secret set QV_SIGNING_P12_PASSWORD --env release`.
7. Type the p12 password when `gh` asks. The value does not show on the screen.
8. Run `gh secret set QV_SPARKLE_ED_PRIVATE_KEY --env release < ~/quickvault-secrets/sparkle-private-key`.

Never put a secret value on the command line. Never commit a secret. Never paste a secret in a chat.

### Back up the secrets

1. Copy `quickvault-signing.p12` to an offline storage device.
2. Write the p12 password in a password manager.
3. Copy `sparkle-private-key` to the offline storage device.
4. Delete the `~/quickvault-secrets` folder from the Mac.

## Make a release

1. Make sure that the `main` branch has the commit to release.
2. Make sure that CI passes on that commit.
3. Run `git tag vX.Y.Z` on that commit. Use digits only. Example: `v0.1.0`.
4. Run `git push origin vX.Y.Z`.
5. Open the Actions tab on GitHub.
6. Watch the "Release" workflow until it ends.
7. Open the Releases page. Make sure that the release has `QuickVault-X.Y.Z.dmg` and `appcast.xml`.
8. Open `Casks/quickvault.rb` on `main`. Make sure that the commit "cask: quickvault X.Y.Z" is there.
9. Download the DMG. Open the app. Make sure that it starts.

The workflow stops if the tag is not on `main`.
It stops if the certificate hash differs from `scripts/signing/expected-leaf.txt`.
It stops if the Sparkle public key is missing from the app, or if the DMG signature does not match that key.
The workflow builds the app, signs it, and makes the DMG and the appcast.
It creates the GitHub release. It commits the cask update to `main`.

Branch protection on `main` blocks the commit of the bot. Then the cask step fails. Update the cask by hand, as the next section says.

### If the cask step fails

The release can exist while the cask step fails. A new run then fails at `gh release create`.

1. Open the failed run. Read the error.
2. Find the SHA-256 of the DMG: `shasum -a 256 QuickVault-X.Y.Z.dmg`.
3. Run `scripts/update-cask.sh X.Y.Z SHA256` with the real values.
4. Commit `Casks/quickvault.rb` to `main`.

Or delete the release and the tag, then make the tag again:

1. Run `gh release delete vX.Y.Z --cleanup-tag`.
2. Run `git tag -d vX.Y.Z`.
3. Fix the cause of the failure.
4. Do the steps of "Make a release" again.

## If you lose the certificate

A new certificate changes the designated requirement of the app.
Each user must give the Accessibility permission again one time.

1. Restore `quickvault-signing.p12` from the offline backup. Use the saved password.
2. Run `security import quickvault-signing.p12 -k ~/Library/Keychains/login.keychain-db -T /usr/bin/codesign`.
3. Enter the p12 password when `security` asks.

If the backup is lost, do these steps:

1. Delete the old certificate in Keychain Access, if it is still there.
2. Do the steps of "Make the signing certificate".
3. Update the environment secrets `QV_SIGNING_P12_BASE64` and `QV_SIGNING_P12_PASSWORD`.
4. Update `scripts/signing/expected-leaf.txt` with the new hash.
5. Tell the users to give the Accessibility permission again after the next update.
6. Make an offline backup of the new p12 file and its password.
