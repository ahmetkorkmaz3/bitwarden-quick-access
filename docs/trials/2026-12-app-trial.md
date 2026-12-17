# Plan 3 app trial (Task 12)

Date: 2026-12-17. Mac: the user's own Mac. App: Release build, ad-hoc signature, x86_64 and arm64.

## Result

All 10 checks passed.

| # | Check | Result |
|---|---|---|
| 1 | `⇧⌘Space` opens the panel. The search field has focus. The front app does not change. | Pass |
| 2 | `Esc` closes the panel. A click on another app also closes it. | Pass |
| 3 | The search finds the correct item. The arrow keys and `Enter` work. | Pass |
| 4 | The app copies the password, the username and the TOTP. The clipboard clears after 90 seconds. | Pass |
| 5 | Large type (`⌘L`) and open website (`⌘O`) work. | Pass |
| 6 | A reprompt item shows one Touch ID prompt. The prompt text is in Turkish. | Pass |
| 7 | The vault locks when the Mac goes to sleep. | Pass |
| 8 | The menu bar icon shows the lock state. "Sync Now" ends with no error. | Pass |
| 9 | The hotkey and the timeout change in the settings. | Pass |
| 10 | `⌘V` and `⌘Z` work in the search field. | Pass |

Measurements: the user did not give numbers for the panel speed, the Touch ID speed or the idle memory and CPU. The user found no speed problem.

## Change from the trial

The user asked for one change: the unlock window must show Touch ID first. The master password must be the second choice.

- When the account has a Touch ID entry, the window shows one "Unlock with Touch ID" button and prompts one time by itself.
- "Use master password" shows the password field. "Use Touch ID" goes back.
- A cancelled prompt keeps the Touch ID button. A refused entry shows the password field.
- With no entry, the window shows the password field, as before.

Tests after the change: 218 Swift tests pass (8 new). Release build: pass.
