# Plan 5 update trial (Task 7)

Date: 2026-12-17. Mac: the Mac of the user. Certificate: "QuickVault Self-Signed" (one certificate, made by the user). Sparkle 2.11.0.

Setup: 0.1.0 (build 1) in `/Applications`, with Accessibility given one time. 0.1.1 (build 2) in a signed DMG. A local feed on `http://127.0.0.1:8000`, selected with the `QVUpdateFeedOverride` default.

## Result

| # | Check | Result |
|---|---|---|
| 1 | Sparkle shows 0.1.1 and installs it. | Pass |
| 2 | The app opens again as 0.1.1 (build 2). | Pass |
| 3 | Fill works without a new Accessibility permission. | Pass: a fill 30 s after the relaunch, 111 ms |
| 4 | Touch ID unlock works. | Not tested |
| 5 | A feed with a changed EdDSA signature does not install. | Pass |

Evidence from the feed server and the installed app:

- The server got the bad feed and the DMG, then the good feed and the DMG again. The second DMG download shows that the bad update did not install.
- 0.1.0 and 0.1.1 have the same designated requirement: `certificate leaf = H"50f5df14…"`.
- The updated app has no `com.apple.quarantine` attribute. macOS showed no Gatekeeper block after the update.

Touch ID: a Touch ID entry stays in memory only (Plan 3 ruling R6). After the relaunch, the first unlock uses the master password. The trial did not test the next Touch ID unlock.

## Measurements

| Measure | Values (ms) |
|---|---|
| Panel show | 20 to 34 |
| Fill, total | 111, 138 |

## Incident during the trial

Before the trial, I found a broken keychain search list on the Mac of the user. Two entries kept a leading whitespace, so macOS read them as wrong paths. The login keychain fell out of the list. A test run in the same work session caused it. The exact run is not known. I restored the list after the user said yes. Commit `861b991` adds a guard. The tests check each saved path before they change the list. They read the list back after the restore.

## Not tested

- The first install from a quarantined DMG download with "Open Anyway".
- An update signed with a different certificate.
- The release workflow on a GitHub runner.
