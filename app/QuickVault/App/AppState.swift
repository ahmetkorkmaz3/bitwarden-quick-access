import Combine
import CoreServices
import Foundation
import QuickVaultCore

/// The state of the global shortcut. Task 6 writes it.
enum HotkeyStatus: Equatable, Sendable {
    case notRegistered
    case registered
    /// Carbon `RegisterEventHotKey` failed with this `OSStatus` (for example the combo
    /// belongs to another app). The menu and the settings show it.
    case failed(Int32)
}

/// The state of the last sync of the unlocked accounts.
enum SyncStatus: Equatable, Sendable {
    case idle
    case syncing
    case synced(Date)
    case failed(UserFacingError)
}

/// The shared app state. The menu, the panel and the windows read it; the parts that
/// belong to later tasks hook in through the `on...` closures.
@MainActor
final class AppState: ObservableObject {
    let vault: any VaultAPI
    @Published var settings: Settings

    @Published private(set) var accounts: [AccountView] = []
    @Published var hotkeyStatus: HotkeyStatus = .notRegistered
    @Published var syncStatus: SyncStatus = .idle
    @Published var lastError: UserFacingError?
    /// Accounts whose session ended (a sync gave `sessionExpired`, or a policy logged them
    /// out). The vault stays open; the menu shows "Sign in again" (ruling R3).
    @Published private(set) var sessionExpiredAccounts: Set<String> = []
    /// Accounts whose encryption key changed (`keyRotated`). The vault stays open; the menu
    /// shows a warning with "Remove and add again" (spec 9).
    @Published private(set) var keyRotatedAccounts: Set<String> = []
    /// Sends when the vault content changed without an account change (a sync with
    /// `changed == true`): the panel reloads the selected item (ruling R17).
    let vaultChanges = PassthroughSubject<Void, Never>()
    /// Bumped by every lock the app makes (a lock event, "Lock All", a lock of one account,
    /// an idle lock). Code that awaits an unlock or a login reads it before the await: a
    /// different value after it means a lock won the race, so nothing may open (R19).
    private(set) var lockGeneration: UInt64 = 0
    /// The running syncs and unlocks per account (`SyncScheduler`, `UnlockModel`). The
    /// settings do not remove an account while work on it runs.
    @Published private(set) var accountWork: [String: Int] = [:]

    /// Opens the search panel (the menu's "Open QuickVault").
    var onOpenPanel: () -> Void = {}
    /// The global shortcut was pressed: shows or hides the panel.
    var onHotkey: () -> Void = {}
    /// Opens the login window to add an account (Task 10).
    var onAddAccount: () -> Void = {}
    /// Opens the settings window (Task 11).
    var onOpenSettings: () -> Void = {}
    /// Opens the unlock window for a locked account (Task 10). `nil`: the window lets the
    /// user choose the account (the panel's "N locked accounts" hint).
    var onUnlockRequested: (AccountView?) -> Void = { _ in }
    /// The menu's "Lock All". `LockMonitor` replaces it (it also clears the panel and
    /// closes the windows).
    var onLockAll: () -> Void = {}
    /// The menu's "Sync Now". `SyncScheduler` replaces it.
    var onSyncNow: () -> Void = {}
    /// Syncs one account (a resumed session). `SyncScheduler` replaces it.
    var onSyncAccount: (String) -> Void = { _ in }
    /// "Sign in again" for an account with an ended session (Task 10's login window).
    var onSignInAgain: (AccountView) -> Void = { _ in }
    /// "Remove and add again" for an account with a changed key.
    var onRemoveAndAddAgain: (AccountView) -> Void = { _ in }
    /// An account was removed from this Mac (its Touch ID entry goes too).
    var onAccountRemoved: (String) -> Void = { _ in }

    init(vault: any VaultAPI, settings: Settings) {
        self.vault = vault
        self.settings = settings
        onLockAll = { [weak self] in self?.lockAll() }
        onSyncNow = { [weak self] in
            guard let self else { return }
            Task { await self.syncNow() }
        }
    }

    func beginAccountWork(_ accountId: String) {
        accountWork[accountId, default: 0] += 1
    }

    func endAccountWork(_ accountId: String) {
        guard let count = accountWork[accountId] else { return }
        accountWork[accountId] = count > 1 ? count - 1 : nil
    }

    /// True while a sync or an unlock of the account runs.
    func isAccountBusy(_ accountId: String) -> Bool { accountWork[accountId] != nil }

    /// The generation of the last lock of every account (`lockAll`).
    private var lastLockAllGeneration: UInt64 = 0
    /// The generation of the last lock of each account.
    private var lastAccountLockGeneration: [String: UInt64] = [:]

    /// A lock happened (see `lockGeneration`). `accounts` nil: every account.
    func noteLock(accounts: [String]? = nil) {
        lockGeneration &+= 1
        if let accounts {
            for id in accounts { lastAccountLockGeneration[id] = lockGeneration }
        } else {
            lastLockAllGeneration = lockGeneration
        }
    }

    /// True when a lock since `generation` was a lock of every account or of `accountId`.
    /// False: only other accounts locked (the shared generation changed for them, M-2).
    func lockAffects(_ accountId: String, since generation: UInt64) -> Bool {
        lastLockAllGeneration > generation || (lastAccountLockGeneration[accountId] ?? 0) > generation
    }

    // MARK: Account flags

    func markSessionExpired(_ accountId: String) {
        sessionExpiredAccounts.insert(accountId)
    }

    func markKeyRotated(_ accountId: String) {
        keyRotatedAccounts.insert(accountId)
    }

    /// A sync or a new session worked: the account's warnings go.
    func clearAccountWarnings(_ accountId: String) {
        if sessionExpiredAccounts.contains(accountId) { sessionExpiredAccounts.remove(accountId) }
        if keyRotatedAccounts.contains(accountId) { keyRotatedAccounts.remove(accountId) }
    }

    /// The vault content changed (ruling R17).
    func vaultDidChange() {
        vaultChanges.send()
    }

    /// Locks the account and deletes its files on this Mac. The Touch ID entry goes too.
    func removeAccount(accountId: String) throws(UserFacingError) {
        do {
            try vault.removeAccount(accountId: accountId)
        } catch {
            lastError = error
            refreshAccounts()
            throw error
        }
        clearAccountWarnings(accountId)
        onAccountRemoved(accountId)
        refreshAccounts()
    }

    var anyUnlocked: Bool { accounts.contains(where: \.unlocked) }

    // MARK: Global shortcut

    /// The registered global shortcut, or `nil`.
    private var hotKey: HotKey?

    /// Registers `settings.hotkey` (at launch). A failure is kept in `hotkeyStatus`, and
    /// the app keeps running: the menu opens the panel too.
    @discardableResult
    func registerHotkey() -> Bool {
        hotKey = nil
        do {
            hotKey = try makeHotKey(settings.hotkey)
            hotkeyStatus = .registered
            return true
        } catch {
            hotkeyStatus = Self.status(for: error)
            return false
        }
    }

    /// Releases the global shortcut.
    func unregisterHotkey() {
        hotKey = nil
        hotkeyStatus = .notRegistered
    }

    /// Replaces the global shortcut (the settings window). The old registration is
    /// released first, so the new combo may reuse its key. If the new combo fails, the old
    /// one is registered again, `settings.hotkey` keeps the old value and the error is
    /// thrown. On success `settings.hotkey` holds the new combo; the caller saves the
    /// settings.
    func changeHotkey(to combo: KeyCombo) throws(HotKeyError) {
        guard combo.isValid else { throw .invalidCombo }
        hotKey = nil
        do {
            hotKey = try makeHotKey(combo)
        } catch {
            registerHotkey()  // Restore the old combo (or report why it failed too).
            throw error
        }
        settings.hotkey = combo
        hotkeyStatus = .registered
    }

    private func makeHotKey(_ combo: KeyCombo) throws(HotKeyError) -> HotKey {
        try HotKey(combo: combo) { [weak self] in self?.onHotkey() }
    }

    private static func status(for error: HotKeyError) -> HotkeyStatus {
        switch error {
        case .invalidCombo: .failed(OSStatus(paramErr))
        case .registrationFailed(let status): .failed(status)
        }
    }

    /// Reads the account list again (after a lock, an unlock, a timeout or a sync).
    func refreshAccounts() {
        let fresh = vault.accounts()
        if fresh != accounts { accounts = fresh }
    }

    func lockAll() {
        noteLock()
        vault.lockAll()
        refreshAccounts()
    }

    /// Locks one account. A failure is kept in `lastError`.
    func lock(accountId: String) {
        noteLock(accounts: [accountId])
        do {
            try vault.lock(accountId: accountId)
        } catch {
            lastError = error
        }
        refreshAccounts()
    }

    /// Syncs every unlocked account, one after the other. A failure leaves the vault open
    /// and is reported in `syncStatus` and `lastError`. (Task 10's scheduler adds the timer,
    /// the one-sync-per-account rule and the lock on an unexpected error.)
    func syncNow() async {
        let open = accounts.filter(\.unlocked)
        guard !open.isEmpty, syncStatus != .syncing else { return }
        syncStatus = .syncing
        var failure: UserFacingError?
        for account in open {
            do {
                _ = try await vault.sync(accountId: account.id)
            } catch {
                failure = failure ?? error
            }
        }
        refreshAccounts()
        if let failure {
            syncStatus = .failed(failure)
            lastError = failure
        } else {
            syncStatus = .synced(Date())
        }
    }
}
