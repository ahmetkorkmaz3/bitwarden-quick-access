# Plan 4 fill trial (Task 7)

Date: 2026-12-17. Mac: the user's own Mac. App: Release build, ad-hoc signature, x86_64 and arm64.
Browser: Chrome only. The user did not test Safari and Firefox in this trial.

## Result

| # | Check | Result |
|---|---|---|
| 1 | On a login page the panel shows the matching item first with the "Suggested" label. | Pass in Chrome, after fix 2 |
| 2 | In an app the panel shows the item with a matching name first. | Not tested |
| 3 | `↩` fills the username and the password. | Pass in Chrome, after fixes 1, 3 and 4 |
| 3 | `⌘↩` also sends the form. `⌥↩` fills the TOTP. | Not tested |
| 4 | With the focus in a password field, only the password is typed. | Pass in Chrome |
| 5 | On a page that does not match, the prompt shows the site name. "Cancel" types nothing. | Partly tested, see finding A |
| 6 | A change to another app before `↩` types nothing and shows a message. | Not tested |
| 7 | A password with `ğüşiöç` is typed correctly on a Turkish keyboard. | Not tested |
| 8 | After a fill the TOTP is on the clipboard. | Not tested |
| 9 | Without Accessibility access the message and the settings button show. | Partly: after each new build the fill stopped for this reason. The button was not checked. |

## Measurements

From the `perf` log of the trial session.

| Measure | Count | Median | 95th percentile | Max |
|---|---|---|---|---|
| Panel show (ms) | 147 | 11 | 40 | 56 |
| Search keystroke (ms) | 1118 | 0 | 1 | 3 |
| Fill in Chrome, total (ms) | 2 | - | - | 174 |

Idle memory: 80 MB RSS. Idle CPU: 0.0%.

## Fixes from the trial

1. Chrome did not give the focused field. The app now turns on the Chrome web accessibility tree and waits up to 400 ms for the focus.
2. The page address came from AppleScript, which could give the tab of another window. A localhost item then showed as "Suggested". The app now reads the address with Accessibility from the focused window only, and sends no Apple Events.
3. On a two-step page the username and the password went into the same field. After the Tab, the app now types the password only when the focus is a password field. Otherwise it shows "Username filled. Go to the password step, then fill again."
4. Chrome turns on secure keyboard entry in a password field. The app stopped because it saw this as a block from another app. Now only secure keyboard entry from another app stops the fill.

## Open findings

- A: Two times, the fill stopped with "Click the field, then fill again" after the site prompt. A third fill after the prompt reached the field. The focus of Chrome is possibly not ready when the prompt closes.
- The Accessibility permission must be given again after each build, because the ad-hoc signature changes. Plan 5 adds a stable signature.
