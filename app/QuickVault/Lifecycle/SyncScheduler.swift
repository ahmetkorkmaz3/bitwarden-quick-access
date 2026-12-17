import Combine
import Foundation
import QuickVaultCore

/// Background sync: when an account unlocks, every 5 minutes while an account is open (no
/// timer otherwise), and on the menu's "Sync Now".
///
/// - One sync per account at a time (R7/R9): a request for an account whose sync runs is
///   dropped, not queued.
/// - Results go to `AppState.syncStatus` (the menu's error row). A failure leaves the vault
///   open. `sessionExpired` marks the account (menu: "Sign in again"); `keyRotated` marks
///   it (menu: a warning with "Remove and add again"). An unexpected error (`.other`) locks
///   the account (spec 9).
/// - A sync with `changed == true` tells the panel to reload (R17).
/// - `locked` (a lock event came during the sync) is silent: no "Sync failed". So is any
///   result of an account that was removed during its sync.
/// - A new account (one that was not listed before) does not sync on its unlock: the
///   core's `finish` synced it to make it. A later unlock syncs it as usual.
@MainActor
final class SyncScheduler {
    static let interval: Duration = .seconds(300)

    private let appState: AppState
    private let clock: any ClockProtocol
    private let now: () -> Date
    private var running: [String: Task<Void, Never>] = [:]
    /// The errors of the syncs since the last idle moment.
    private var roundErrors: [UserFacingError] = []
    private var timer: (any ScheduledAction)?
    private var unlockedIds: Set<String> = []
    private var knownIds: Set<String> = []
    /// The status before the running round: a round with only silent results keeps it.
    private var statusBeforeRound: SyncStatus = .idle
    private var roundSucceeded = false
    private var accountsSubscription: AnyCancellable?

    init(appState: AppState, clock: any ClockProtocol, now: @escaping () -> Date = { Date() }) {
        self.appState = appState
        self.clock = clock
        self.now = now
    }

    var isTimerScheduled: Bool { timer != nil }

    /// The accounts whose sync runs now.
    var inFlightAccounts: Set<String> { Set(running.keys) }

    /// Starts watching the accounts and takes over the menu's "Sync Now". The accounts open
    /// now do not sync (no unlock happened).
    func start() {
        unlockedIds = Set(appState.accounts.filter(\.unlocked).map(\.id))
        knownIds = Set(appState.accounts.map(\.id))
        updateTimer()
        appState.onSyncNow = { [weak self] in self?.syncNow() }
        appState.onSyncAccount = { [weak self] id in self?.sync(accountId: id) }
        // `@Published` sends the new value before it is stored: use the value.
        accountsSubscription = appState.$accounts
            .dropFirst()
            .sink { [weak self] accounts in
                MainActor.assumeIsolated { self?.accountsChanged(accounts) }
            }
    }

    func stop() {
        accountsSubscription = nil
        timer?.cancel()
        timer = nil
    }

    /// Syncs every open account (the menu, the timer).
    func syncNow() {
        for account in appState.accounts where account.unlocked {
            sync(accountId: account.id)
        }
    }

    /// Syncs one account, unless its sync runs already.
    func sync(accountId: String) {
        guard running[accountId] == nil else { return }
        if running.isEmpty {
            statusBeforeRound = appState.syncStatus
            roundSucceeded = false
        }
        if appState.syncStatus != .syncing { appState.syncStatus = .syncing }
        appState.beginAccountWork(accountId)
        running[accountId] = Task { [weak self] in
            let result: Result<SyncReport, UserFacingError>
            do {
                guard let vault = self?.appState.vault else { return }
                result = .success(try await vault.sync(accountId: accountId))
            } catch {
                result = .failure(UserFacingError(any: error))
            }
            self?.finish(accountId: accountId, result: result)
        }
    }

    /// Waits until no sync runs (the tests).
    func waitUntilIdle() async {
        while let task = running.values.first {
            await task.value
        }
    }

    // MARK: Internals

    private func finish(accountId: String, result: Result<SyncReport, UserFacingError>) {
        running[accountId] = nil
        appState.endAccountWork(accountId)
        // The account was removed during the sync: its result means nothing to the user.
        let removed = !appState.vault.accounts().contains { $0.id == accountId }
        switch removed ? .failure(.locked) : result {
        case .success(let report):
            roundSucceeded = true
            appState.clearAccountWarnings(accountId)
            if report.changed { appState.vaultDidChange() }
        case .failure(.locked):
            // A lock event came during the sync: nothing failed for the user.
            break
        case .failure(let error):
            roundErrors.append(error)
            switch error {
            case .sessionExpired:
                appState.markSessionExpired(accountId)
            case .keyRotated:
                appState.markKeyRotated(accountId)
            case .other:
                // Spec 9: an unexpected error locks the account.
                appState.lock(accountId: accountId)
            default:
                break
            }
        }
        guard running.isEmpty else { return }
        if let failure = roundErrors.first {
            appState.syncStatus = .failed(failure)
            appState.lastError = failure
        } else if roundSucceeded {
            appState.syncStatus = .synced(now())
        } else {
            appState.syncStatus = statusBeforeRound == .syncing ? .idle : statusBeforeRound
        }
        roundErrors = []
        appState.refreshAccounts()
    }

    private func accountsChanged(_ accounts: [AccountView]) {
        let open = Set(accounts.filter(\.unlocked).map(\.id))
        // An account that was not listed before is new: `finish` synced it already.
        let newlyUnlocked = open.subtracting(unlockedIds).intersection(knownIds)
        unlockedIds = open
        knownIds = Set(accounts.map(\.id))
        // Keep the account order of the list.
        for account in accounts where newlyUnlocked.contains(account.id) {
            sync(accountId: account.id)
        }
        updateTimer()
    }

    private func updateTimer() {
        if unlockedIds.isEmpty {
            timer?.cancel()
            timer = nil
        } else if timer == nil {
            scheduleTimer()
        }
    }

    private func scheduleTimer() {
        timer = clock.schedule(after: Self.interval) { [weak self] in
            guard let self else { return }
            timer = nil
            syncNow()
            updateTimer()
        }
    }
}
