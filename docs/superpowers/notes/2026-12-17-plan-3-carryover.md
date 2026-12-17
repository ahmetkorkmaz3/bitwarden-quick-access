# Plan 3 carry-over

This note comes from the Plan 3 ledger. Plan 4 reads this note before it starts.

## Rulings

Each line gives the decision and the cost if the decision is wrong.

- R1: Task 0 went into Task 4. The build script needs both targets. Cost: none.
- R2: `last_sync_revision` moved into `SealedState`. Old headers migrate one time. Cost: one migration path to keep.
- R3: The LogOut timeout action locks and clears the refresh token. The encrypted cache stays on disk. Cost: weaker than a Bitwarden log out. A full log out can come later.
- R4: `build-core.sh` accepts `Debug` and `Release` from Xcode. Cost: none.
- R5: Task 8 defined `BiometricVerifier`. Task 9 gave the real one. Cost: none.
- R6: Touch ID entries stay in memory only. The spec text says "file", but the behavior is the same. Cost: add a file if a restart must keep Touch ID.
- R7: One sync for each account at a time. Cost: a second sync of the same account does not run at the same time.
- R8 and R9: Small Task 1 and Task 3 findings went into Tasks 2 and 4. `LoginDone` carries the device id and the region. Cost: none.
- R10: Release builds use `-destination 'generic/platform=macOS'`. Cost: none.
- R11: The panel hides when an own window closes and no own window has key. Cost: none.
- R12: The detail shows plain fields. Only hidden fields are masked (spec 2.7). Cost: none.
- R13: In the search field, the edit shortcuts win (`⌘X`, `⌘V`, `⌘A`, `⌘Z`). `⌘C` copies a text selection, else it runs the item action. Cost: none.
- R14: Swift localizes the known field labels. Custom field names stay as the user wrote them. Cost: none.
- R15: The "N locked" hint lets the unlock window choose the account. Cost: none.
- R16: A query change moves the focus back to the list. Cost: none.
- R17: A vault change reloads the selected item's detail. Cost: none.
- R18: `SecureEnclaveBox` has a round-trip test. One Touch ID prompt for each unlock. Cost: none.
- R19: A lock generation counter in Rust and Swift stops an unlock that races a lock. Cost: an unlock during a lock of another account can fail one time.
- R20: After sign-in, a locked account opens the unlock window. Cost: none.
- R21: One fix wave closed the final review findings I-1, I-2, I-3, M-1, M-2 and M-3. Cost: none.

## Trial change

The unlock window shows Touch ID first and prompts one time by itself. "Use master password" shows the password field. See `docs/trials/2026-12-app-trial.md`.

## Parked for Plan 4

- M-2 success path: a lock of another account during an unlock relocks this account with no retry and no message. The account stays locked, so it is safe. Fix: check `lockAffects` before `relock`.
- After the Touch ID prompt, the panel gets key again. This also occurs when the user went to another app during the prompt. The trial found no problem.
- `UnlockModel` can loop between `sessionExpired` and the unlock window. This is likely unreachable, because unlock is offline.
- `afterUnlock` ignores a different account choice in the unlock window picker.
- M-5: typing can stall during a large sync. Measure it, then fix it.
- The trial gave no numbers for panel speed, Touch ID speed, idle memory or CPU. Measure them in Plan 4.
