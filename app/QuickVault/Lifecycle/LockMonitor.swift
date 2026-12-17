import AppKit
import Combine
import QuickVaultCore

/// Locks the vault on the system's lock events and runs the idle timeout.
///
/// - Events: `NSWorkspace.willSleepNotification`,
///   `NSWorkspace.sessionDidResignActiveNotification` (user switch), the distributed
///   `com.apple.screenIsLocked`, and the menu's "Lock All". Each one locks every account,
///   clears the panel's values and detail, and calls `onLock` (the panel hides, the own
///   windows close). Touch ID entries stay: they are for the next unlock.
/// - Idle timeout: `vault.tick()` every 30 seconds, only while an account is open (no
///   timer otherwise: idle CPU about 0%), and at each panel show. A `logOut` result (a
///   policy) calls `onLoggedOut`. The account is locked: the first sync after the next
///   unlock gives `sessionExpired`, and then the menu asks to sign in again (R3).
@MainActor
final class LockMonitor {
    static let tickInterval: Duration = .seconds(30)
    static let screenIsLocked = Notification.Name("com.apple.screenIsLocked")

    /// A lock event: hide the panel and close the own windows.
    var onLock: () -> Void = {}
    /// A policy logged the account out: forget what can open it without the server (the
    /// Touch ID entry).
    var onLoggedOut: (String) -> Void = { _ in }

    private let appState: AppState
    private let searchModel: SearchModel
    private let clock: any ClockProtocol
    private let workspaceCenter: NotificationCenter
    private let distributedCenter: NotificationCenter
    private var observers: [(NotificationCenter, any NSObjectProtocol)] = []
    private var accountsSubscription: AnyCancellable?
    private var tickTimer: (any ScheduledAction)?

    init(
        appState: AppState, searchModel: SearchModel, clock: any ClockProtocol,
        workspaceCenter: NotificationCenter = NSWorkspace.shared.notificationCenter,
        distributedCenter: NotificationCenter = DistributedNotificationCenter.default()
    ) {
        self.appState = appState
        self.searchModel = searchModel
        self.clock = clock
        self.workspaceCenter = workspaceCenter
        self.distributedCenter = distributedCenter
    }

    var isTickScheduled: Bool { tickTimer != nil }

    /// Starts listening and takes over the menu's "Lock All".
    func start() {
        stop()
        observe(workspaceCenter, NSWorkspace.willSleepNotification)
        observe(workspaceCenter, NSWorkspace.sessionDidResignActiveNotification)
        observe(distributedCenter, Self.screenIsLocked)
        appState.onLockAll = { [weak self] in self?.lockAll() }
        accountsSubscription = appState.$accounts
            .map { $0.contains(where: \.unlocked) }
            .removeDuplicates()
            .sink { [weak self] anyUnlocked in
                MainActor.assumeIsolated { self?.updateTimer(anyUnlocked: anyUnlocked) }
            }
    }

    func stop() {
        for (center, observer) in observers { center.removeObserver(observer) }
        observers = []
        accountsSubscription = nil
        tickTimer?.cancel()
        tickTimer = nil
    }

    /// Locks every account and clears what the app shows.
    func lockAll() {
        appState.lockAll()
        searchModel.clearForLock()
        onLock()
    }

    /// One idle check (`vault.tick()`).
    func tick() {
        let timedOut = appState.vault.tick()
        if !timedOut.isEmpty { appState.noteLock(accounts: timedOut.map(\.accountId)) }
        // A policy log-out: the account is locked, so "Sign in again" is not offered now (a
        // resume needs an open account). The first sync after the next unlock gives
        // `sessionExpired` and marks it (R3, I-2).
        for entry in timedOut where entry.logOut {
            onLoggedOut(entry.accountId)
        }
        if !timedOut.isEmpty { appState.refreshAccounts() }
    }

    // MARK: Internals

    private func observe(_ center: NotificationCenter, _ name: Notification.Name) {
        // No queue: the block runs on the posting thread. The workspace and distributed
        // centers post on the main thread; any other thread hops to it.
        let observer = center.addObserver(forName: name, object: nil, queue: nil) { [weak self] _ in
            if Thread.isMainThread {
                MainActor.assumeIsolated { self?.lockAll() }
            } else {
                Task { @MainActor in self?.lockAll() }
            }
        }
        observers.append((center, observer))
    }

    private func updateTimer(anyUnlocked: Bool) {
        if anyUnlocked {
            if tickTimer == nil { scheduleTick() }
        } else {
            tickTimer?.cancel()
            tickTimer = nil
        }
    }

    private func scheduleTick() {
        tickTimer = clock.schedule(after: Self.tickInterval) { [weak self] in
            guard let self else { return }
            tickTimer = nil
            tick()
            // `tick` may lock the last open account: the subscription then left no timer.
            if appState.anyUnlocked, tickTimer == nil { scheduleTick() }
        }
    }
}
