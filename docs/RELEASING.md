# Release runbook

This runbook is for the maintainer. Do each step in order.

## One-time setup

### Turn on private vulnerability reporting

1. Open the repository settings on GitHub.
2. Open "Code security".
3. Turn on "Private vulnerability reporting".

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

### Set the three GitHub secrets

1. Run `base64 -i ~/quickvault-secrets/quickvault-signing.p12 | gh secret set QV_SIGNING_P12_BASE64`.
2. Run `gh secret set QV_SIGNING_P12_PASSWORD`.
3. Type the p12 password when `gh` asks. The value does not show on the screen.
4. Run `gh secret set QV_SPARKLE_ED_PRIVATE_KEY < ~/quickvault-secrets/sparkle-private-key`.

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

The workflow builds the app, signs it, and makes the DMG and the appcast.
It creates the GitHub release. It commits the cask update to `main`.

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
3. Update the secrets `QV_SIGNING_P12_BASE64` and `QV_SIGNING_P12_PASSWORD`.
4. Tell the users to give the Accessibility permission again after the next update.
5. Make an offline backup of the new p12 file and its password.
