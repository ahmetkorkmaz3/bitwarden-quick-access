# Plan 2 carry-over

Plan 2 (core vault) is merged into main on 2026-12-17. This note keeps the open items
from the Plan 2 ledger. Plan 3 reads this note before it starts.

## Plan 3 Task 0

- manager-level unlock_*, sync (fetch without lock + short apply), reveal, totp, record_use, verify_master_password, resume_session, item(ItemId); make account_mut and Account::lock pub(crate); cache merged usage; replace-account flow for KeyRotated; M3 field presence list, M4 grant bound to unlock epoch, M8 last_sync_revision into sealed state, M9 newer-version header handling, M10 limit after filter, M11 single time source, M12 pub(crate) sweep, M13 logOut timeout action, orphan dir cleanup, prelogin on profile-only fallback.

## Open findings

- M6 typo score ranks 1-edit neighbors above real substring hits for 4-7 letter queries ("mail": Mall/Maid above Gmail) — Ruling: real and user-visible in Step 6; no second fix wave, surfaced to user as a one-change option.
- resume_session returns KeyRotated for a login of another user (misleading text; nothing written) — Ruling: Plan 3 Task 0 (JWT sub check).
- rotation without profile private key -> offline lockout after next lock — Ruling: Plan 3 Task 0 (do not adopt new protected key without private key, or treat all-skipped as KeyRotated).

## Rulings

- P1: T7 adds serde Serialize/Deserialize to Region, ClientId and Kdf (stable, explicit field names). — needed for AccountHeader — cost: none.
- P2: T10 Step 6 runs with the user; controller stops there and runs the final review before it.
- P3: Plan 1 rule R15 (one bad entry never locks the whole vault) applies to every task.
- P4: cipher types the core does not model (server 6-8 BankAccount, DriversLicense, Passport, and future ones) must stay searchable: Task 3 summarize maps them to SummaryKind::Other (name, notes, custom fields only). — R15 spirit, 1Password parity — cost: one extra enum variant.
- P5: carry into Task 3 — `favorite` uses a lenient deserializer (null/non-bool -> false) so one odd value cannot drop a cipher (R15). — cost: none.
- P6 (carry into Task 8): TOTP seed reveal follows view_password like Password (Display/Copy -> PasswordHidden, Fill allowed); Account::totp() still returns the generated 6-digit code through an internal path. — the seed is a long-term credential; fail closed — cost: hide-password users cannot copy the seed (they can copy the code).
- P7 (carry into Task 8): RepromptGrant binds to one account id and expires after 5 minutes (injectable clock). — one grant must not unlock every account forever — cost: a second prompt after 5 minutes.
- P8: keep TOTP strict (unknown algorithm / non-numeric digits -> Protocol error) instead of Bitwarden's silent SHA1 default; a wrong-algorithm code is useless, an explicit error is clearer; failure is per item. — cost: a malformed otpauth item shows an error where Bitwarden shows a (probably wrong) code.
- Task 6: fix round 1 dispatched — Important: multi-word query cannot span fields ('github ali'); typo fallback worst case unmeasured. Ruling P9: spec 1Password parity binds -> each word must match some field (all words required); add no-hit worst-case perf case with prefilter if needed.
- P10 (carry into Task 7): every on-disk JSON (header.json, sealed state, vault blob envelope) carries a `version: 1` field; unknown higher version -> Storage("unsupported store version") instead of misparse. — UsageStats list format and future schema changes — cost: none.
- P11 (carry into Task 8): write_atomic deletes only stale temps older than 60 s (mtime), so a background sync and a UI write cannot break each other. — cost: a crashed temp lingers up to 60 s.
- P12: accept Account::resume_session (re-login on same device, updates header/tokens) because Vaultwarden rotates refresh tokens on password change; Task 9 manager exposes it. Policies apply to all members (stricter, fail-safe). — cost: owners/admins may get a shorter timeout than Bitwarden gives them.
- P13 (carry into Task 9): AccountManager::lock/lock_all/tick and Account::lock first try to flush a dirty SealedState (best effort, error ignored) so a rotated refresh token is not lost. — cost: one extra disk write on lock.
- P14: one fix wave covers C1, I1, I2, I3, I4, I6 (distinct KeyRotated error only), Task 3 lenient reprompt/view_password + reveal loop test, M1 (uri index drift), M6 (always run typo pass), Send assertions. I5 (manager API boundary) becomes Plan 3 Task 0. M5: ledger correction — Account::lock does not flush; manager lock paths do (P13 holds at manager level). Other minors per triage.

## Minor findings (deferred)

- Task 1: minor (deferred): enc_string.rs:118,139 `&key.enc.into()` stack copy not zeroized (use new_from_slices); KDF range errors stay Crypto; `*.localhost` no longer loopback (stricter, intended).
- Task 2: minor (deferred): lenient_uuid duplicates lenient_enc_string; `fingerprint` fallback untested/uncited; no test for Login type with absent login section.
- Task 3: minor (deferred): strict reprompt/view_password deserialization (lenient version must fail closed); comment at Linked arm; misleading "unknown kind" comment on dead branch; reveal loop test for SshPrivateKey and identity secrets under reprompt.
- Task 4: minor (deferred): StartsWith trailing-dot page host false negative; regex cache evicts arbitrary key.
- Task 6: minor (deferred): browse/app-name scan O(n) per panel open; ß/ø not folded.
- Task 7: minor (deferred): serde_json realloc/unescape leaves unzeroized heap copies; remove TOCTOU narrow window; reads follow symlinked files (MAC-checked); orphan dirs from save_state without header; open() refuses symlinked root (document).
- Task 8: minor (deferred): profile-only fallback pairs new key with old KDF (needs prelogin); orphan files if save_header fails in create_from_login; hand-rolled ct_eq (use subtle if present).
- Task 8: minor (deferred): 0500 test fails as root and restore is not panic-safe (fix with euid skip + drop guard before Plan 5 CI); resume_session partial apply if save_header fails after save_state.
- Task 9: minor (deferred): search rebuilds merged UsageStats per keystroke; add() async without await.
- Task 9: minor (deferred): dirty_account test uses chmod 0500 (fails as root, Unix-only import inside fn); transient fold/normalize allocations not wiped.
- Task 10: minor (deferred): --server missing now exit 1 not clap exit 2; unlock ms includes indexing; wrong password aborts search without account index; login subtitle may be an email username in search output; login-sso --save untested.
