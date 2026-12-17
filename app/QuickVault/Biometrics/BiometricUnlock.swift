import Foundation
import os

/// Touch ID unlock and reprompt (spec 7.1).
///
/// - Enrollment: after an unlock with the master password, `enroll(account:)` exports the
///   user key, seals it in a new `KeyBox` (one Secure Enclave key per entry) and zeroes the
///   exported bytes.
/// - Memory only (ruling R6): the entries (sealed key and creation time) are never written
///   to disk. When the app quits they are gone, so the first unlock after a start always
///   needs the master password.
/// - An entry is removed, and the master password is needed, when it is 14 days old, when
///   Touch ID fails for any reason other than a cancel (for example a change of the enrolled
///   fingers), when the vault refuses the key, and when Touch ID is off in the settings.
///   A cancel keeps the entry and shows nothing.
/// What the unlock window and the lock events need of Touch ID (a fake in the tests).
@MainActor
protocol TouchIDUnlocking: AnyObject {
    func hasEntry(account: String) -> Bool
    @discardableResult
    func enroll(account: String) -> Bool
    /// `stillValid` runs after the Touch ID prompt, before the key opens the vault. False
    /// (a lock event came during the prompt): nothing opens, the result is `.cancelled`.
    func unlock(account: String, stillValid: @escaping @MainActor () -> Bool) async -> BiometricUnlock.Outcome
    func remove(account: String)
}

@MainActor
final class BiometricUnlock: BiometricVerifier, TouchIDUnlocking, TouchIDEntries {
    enum Outcome: Equatable, Sendable {
        case unlocked
        /// The user cancelled Touch ID. The entry stays. Show nothing alarming.
        case cancelled
        /// No entry (none, expired, removed). Ask for the master password.
        case passwordRequired
    }

    /// The lifetime of an entry, from its creation.
    static let lifetime: TimeInterval = 14 * 24 * 60 * 60

    private struct Entry {
        let box: any KeyBox
        let sealed: SealedKey
        let createdAt: Date
    }

    private let vault: any VaultAPI
    private let settings: @MainActor () -> Settings
    private let now: @MainActor () -> Date
    private let makeBox: @MainActor (String, Date) throws -> any KeyBox
    private var entries: [String: Entry] = [:]
    /// The accounts with an open Touch ID prompt. One prompt per account at a time (R18).
    private var inUse: Set<String> = []

    init(
        vault: any VaultAPI,
        settings: @escaping @MainActor () -> Settings,
        now: @escaping @MainActor () -> Date = { Date() },
        makeBox: @escaping @MainActor (String, Date) throws -> any KeyBox = { accountId, createdAt in
            try SecureEnclaveBox(accountId: accountId, createdAt: createdAt)
        }
    ) {
        self.vault = vault
        self.settings = settings
        self.now = now
        self.makeBox = makeBox
    }

    // MARK: Entries

    /// True when the account has a live entry (Touch ID can be offered).
    func hasEntry(account: String) -> Bool { liveEntry(account: account) != nil }

    /// Seals the account's user key for Touch ID. Call it after an unlock with the master
    /// password. A new enrollment replaces the old entry (a new key, a new 14 days).
    /// Returns false when Touch ID is off or the enrollment fails (then no entry).
    @discardableResult
    func enroll(account: String) -> Bool {
        remove(account: account)
        guard settings().touchIDEnabled else {
            removeAll()
            return false
        }
        let createdAt = now()
        do {
            let box = try makeBox(account, createdAt)
            var raw = try vault.exportUserKey(accountId: account)
            defer { raw.wipe() }
            let sealed = try box.seal(raw)
            entries[account] = Entry(box: box, sealed: sealed, createdAt: createdAt)
            return true
        } catch {
            Self.logger.error("Touch ID enrollment failed")
            return false
        }
    }

    /// Removes the account's entry and its key box (the Secure Enclave key reference).
    func remove(account: String) {
        entries[account] = nil
    }

    func removeAll() {
        entries.removeAll()
    }

    /// The settings changed. Touch ID off removes every entry.
    func settingsDidChange(_ settings: Settings) {
        if !settings.touchIDEnabled { removeAll() }
    }

    // MARK: Use

    /// Unlocks a locked account with Touch ID (`vault.unlockUserKey`). A lock event during
    /// the prompt (`stillValid` false) keeps the account locked (R19).
    func unlock(account: String) async -> Outcome {
        await unlock(account: account, stillValid: { true })
    }

    func unlock(account: String, stillValid: @escaping @MainActor () -> Bool) async -> Outcome {
        let reason = String(localized: "unlock your vault")
        return await use(account: account, reason: reason, isUnlock: true, stillValid: stillValid) { vault, key throws(UserFacingError) in
            try vault.unlockUserKey(accountId: account, key: key)
        }
    }

    /// The master password reprompt with Touch ID (`vault.verifyUserKey`). False: ask for the
    /// password, or stop when the task was cancelled (`RepromptPrompt.cancel()`).
    func verify(account: String) async -> Bool {
        let reason = String(localized: "use a protected item")
        let outcome = await use(account: account, reason: reason) { vault, key throws(UserFacingError) in
            try vault.verifyUserKey(accountId: account, key: key)
        }
        return outcome == .unlocked
    }

    /// Opens the entry (the Touch ID prompt), gives the key to `call` and zeroes it.
    /// A second use for the same account while a prompt is open gets `.cancelled` and shows
    /// no second prompt (ruling R18): the first use does the work.
    private func use(
        account: String, reason: String, isUnlock: Bool = false,
        stillValid: @MainActor () -> Bool = { true },
        call: @MainActor (any VaultAPI, Data) throws(UserFacingError) -> Void
    ) async -> Outcome {
        guard let entry = liveEntry(account: account) else { return .passwordRequired }
        guard inUse.insert(account).inserted else { return .cancelled }
        defer { inUse.remove(account) }
        var key: Data
        do {
            key = try await entry.box.open(entry.sealed, reason: reason)
        } catch KeyBoxError.cancelled {
            return .cancelled
        } catch {
            removeIfCurrent(account: account, entry: entry)
            return .passwordRequired
        }
        defer {
            key.wipe()
            TouchIDSignpost.end()
        }
        // Cancelled while the prompt was open, or the entry changed meanwhile (removed,
        // replaced, Touch ID turned off): do not use the key.
        if Task.isCancelled || !stillValid() { return .cancelled }
        guard isCurrent(account: account, entry: entry), settings().touchIDEnabled else {
            return .passwordRequired
        }
        // Touch ID timing: from the successful prompt to the open vault (the prompt itself is
        // not counted). Only the unlock is logged, not the reprompt check.
        let perf = isUnlock ? Perf.begin("TouchIDUnlock") : nil
        do {
            try call(vault, key)
            if let perf { Perf.end(perf) }
            return .unlocked
        } catch {
            // The vault refuses the key (for example the key was rotated): a new enrollment
            // with the master password is needed.
            Self.logger.error("The vault refused the Touch ID key")
            remove(account: account)
            return .passwordRequired
        }
    }

    /// The entry, if it is not expired and Touch ID is on. Removes what is no longer valid.
    private func liveEntry(account: String) -> Entry? {
        guard settings().touchIDEnabled else {
            removeAll()
            return nil
        }
        guard let entry = entries[account] else { return nil }
        let age = now().timeIntervalSince(entry.createdAt)
        // A clock set back before the creation time also ends the entry.
        guard age >= 0, age < Self.lifetime else {
            remove(account: account)
            return nil
        }
        return entry
    }

    private func isCurrent(account: String, entry: Entry) -> Bool {
        entries[account]?.createdAt == entry.createdAt && entries[account]?.sealed == entry.sealed
    }

    private func removeIfCurrent(account: String, entry: Entry) {
        if isCurrent(account: account, entry: entry) { remove(account: account) }
    }

    private static let logger = Logger(subsystem: "org.quickvault.QuickVault", category: "touchid")
}

extension Data {
    /// Overwrites the bytes with zeros (best effort: a copy made earlier is not reached).
    /// Call it on the only reference to the buffer, or the write goes to a new copy.
    mutating func wipe() {
        withUnsafeMutableBytes { bytes in
            guard let base = bytes.baseAddress, bytes.count > 0 else { return }
            _ = memset_s(base, bytes.count, 0, bytes.count)
        }
    }
}
