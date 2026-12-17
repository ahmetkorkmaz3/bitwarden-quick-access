import Foundation
import QuickVaultCore

/// The unlock window: the account, the master password field and the Touch ID button
/// (when the account has an entry).
///
/// - Touch ID first: when the account has an entry, the window starts with Touch ID and
///   prompts one time by itself (`start()`). "Use master password" shows the password
///   field. A refused entry (`passwordRequired`) also shows it.
/// - A master password unlock enrolls Touch ID when it is on in the settings.
/// - `sessionExpired`: the login window opens for a new session (`resumeSession`, R3).
/// - `keyRotated`: the message and "Remove and add again".
/// - The typed password is emptied on each submit and on `close()`. Nothing is logged.
/// - Lock races (R19): each await reads `AppState.lockGeneration` before it. When a lock
///   came during the await, or the window closed, nothing follows: no Touch ID enrollment,
///   no `onUnlocked` (so the panel does not show), and an account that opened anyway is
///   locked again. The account list is always read again after the await, so the timers
///   match the vault. When only another account locked (the generation is shared) and this
///   account opened, it stays open and the unlock succeeds. When the core refused the
///   unlock for that reason, the password unlock runs once more, then shows "The vault
///   locked during unlock" (M-2).
@MainActor
final class UnlockModel: ObservableObject {
    /// How the window asks for the unlock.
    enum Method: Equatable {
        case touchID
        case password
    }

    /// The locked accounts the window offers.
    @Published private(set) var accounts: [AccountView]
    @Published var selectedAccountId: String? {
        didSet {
            if selectedAccountId != oldValue {
                error = nil
                password = ""
                method = firstMethod()
            }
        }
    }
    @Published var password = ""
    @Published private(set) var error: UserFacingError?
    @Published private(set) var isBusy = false
    /// Touch ID when the selected account has an entry, else the password field.
    @Published private(set) var method: Method = .password
    /// A note above the password field (for example "Signed in. Unlock to continue.").
    let notice: String?

    /// The account unlocked (it is open now).
    var onUnlocked: (String) -> Void = { _ in }
    /// The account's session ended: open the login window for it.
    var onSessionExpired: (AccountView) -> Void = { _ in }
    /// "Remove and add again" (the key changed).
    var onRemoveAndAddAgain: (AccountView) -> Void = { _ in }

    private let appState: AppState
    private let touchID: any TouchIDUnlocking
    private var closed = false
    /// `start()` prompts Touch ID one time only.
    private var started = false
    /// The account of the running unlock (`AppState.accountWork`).
    private var busyAccountId: String?

    private func beginBusy(_ accountId: String) {
        isBusy = true
        busyAccountId = accountId
        appState.beginAccountWork(accountId)
    }

    private func endBusy() {
        isBusy = false
        if let busyAccountId { appState.endAccountWork(busyAccountId) }
        busyAccountId = nil
    }

    /// `account` nil: the window lists every locked account (the panel's hint, R15).
    init(appState: AppState, touchID: any TouchIDUnlocking, account: AccountView?, notice: String? = nil) {
        self.appState = appState
        self.touchID = touchID
        self.notice = notice
        let locked = appState.accounts.filter { !$0.unlocked }
        if let account, !locked.contains(where: { $0.id == account.id }) {
            accounts = locked + [account]
        } else {
            accounts = locked
        }
        selectedAccountId = account?.id ?? locked.first?.id
        method = firstMethod()
    }

    var selectedAccount: AccountView? {
        accounts.first { $0.id == selectedAccountId }
    }

    var canUseTouchID: Bool {
        guard let id = selectedAccountId, !isBusy else { return false }
        return touchID.hasEntry(account: id)
    }

    /// The key changed: the window offers "Remove and add again".
    var offersRemove: Bool { error == .keyRotated }

    // MARK: Actions

    /// The window shows: prompt Touch ID one time when it is the method.
    func start() async {
        guard !started else { return }
        started = true
        guard method == .touchID else { return }
        await unlockWithTouchID()
    }

    /// "Use master password".
    func usePassword() {
        method = .password
    }

    /// "Use Touch ID" (from the password field).
    func useTouchID() {
        guard let id = selectedAccountId, touchID.hasEntry(account: id) else { return }
        method = .touchID
    }

    func unlock() async {
        guard let account = selectedAccount, !isBusy else { return }
        let password = password
        self.password = ""
        guard !password.isEmpty else { return }
        beginBusy(account.id)
        error = nil
        defer { endBusy() }
        // At most one retry (M-2).
        for attempt in 0..<2 {
            let generation = appState.lockGeneration
            var failure: UserFacingError?
            do {
                try await appState.vault.unlockPassword(accountId: account.id, password: password)
            } catch {
                failure = error
            }
            // A lock of another account does not undo this unlock: when the account opened and
            // no lock affects it, the success path runs (Plan 3 gap).
            let openedUnaffected = failure == nil && !closed
                && !appState.lockAffects(account.id, since: generation)
            if isCurrent(generation) || openedUnaffected {
                if let failure {
                    appState.refreshAccounts()
                    handle(failure, account: account)
                } else {
                    if appState.settings.touchIDEnabled {
                        touchID.enroll(account: account.id)
                    }
                    didUnlock(account)
                }
                return
            }
            // A lock that affects this account came during the KDF (R19): nothing opens.
            if failure == nil { relock(account) } else { appState.refreshAccounts() }
            // Only another account locked (the lock generation is shared), the window is open
            // and the user still unlocks this account: try once more, then say so (M-2). A lock
            // of this account or of every account stays silent.
            guard !closed, selectedAccountId == account.id,
                  !appState.lockAffects(account.id, since: generation)
            else { return }
            if attempt == 1 { error = .lockedDuringUnlock }
        }
    }

    func unlockWithTouchID() async {
        guard let account = selectedAccount, canUseTouchID else { return }
        beginBusy(account.id)
        error = nil
        let generation = appState.lockGeneration
        let outcome = await touchID.unlock(account: account.id) { [weak self] in
            self?.isCurrent(generation) ?? false
        }
        endBusy()
        guard isCurrent(generation) else {
            if outcome == .unlocked { relock(account) } else { appState.refreshAccounts() }
            return
        }
        switch outcome {
        case .unlocked:
            didUnlock(account)
        case .cancelled:
            break
        case .passwordRequired:
            // The entry is gone (expired, changed fingers, refused key): the password field
            // shows.
            method = .password
        }
    }

    func removeAndAddAgain() {
        guard let account = selectedAccount, offersRemove else { return }
        onRemoveAndAddAgain(account)
    }

    /// The window closes: the typed password goes, and a running unlock does not go on.
    func close() {
        closed = true
        password = ""
    }

    // MARK: Internals

    private func firstMethod() -> Method {
        guard let id = selectedAccountId, touchID.hasEntry(account: id) else { return .password }
        return .touchID
    }

    /// No lock came since `generation` and the window is open.
    private func isCurrent(_ generation: UInt64) -> Bool {
        !closed && appState.lockGeneration == generation
    }

    /// The unlock lost a race with a lock event but the vault opened (the core checks this
    /// too, R19): lock it again and read the accounts.
    private func relock(_ account: AccountView) {
        appState.refreshAccounts()
        if appState.accounts.contains(where: { $0.id == account.id && $0.unlocked }) {
            appState.lock(accountId: account.id)
        }
    }

    private func didUnlock(_ account: AccountView) {
        // An unlock does not end a session warning: only a sync or a new session does.
        appState.refreshAccounts()
        onUnlocked(account.id)
    }

    private func handle(_ error: UserFacingError, account: AccountView) {
        switch error {
        case .sessionExpired:
            appState.markSessionExpired(account.id)
            onSessionExpired(account)
        default:
            self.error = error
        }
    }
}
