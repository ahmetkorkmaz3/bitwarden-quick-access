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

    init(vault: any VaultAPI, settings: Settings) {
        self.vault = vault
        self.settings = settings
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
        vault.lockAll()
        refreshAccounts()
    }

    /// Locks one account. A failure is kept in `lastError`.
    func lock(accountId: String) {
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
