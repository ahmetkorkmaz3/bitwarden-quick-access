import Combine
import Foundation
import LocalAuthentication
import QuickVaultCore
import ServiceManagement

/// "Start at login". `SMAppService.mainApp` in the app, a fake in the tests.
@MainActor
protocol LoginItemService: AnyObject {
    var isEnabled: Bool { get }
    /// macOS registered the item, but the user must allow it in System Settings.
    var requiresApproval: Bool { get }
    func register() throws
    func unregister() throws
}

/// The app's own login item.
@MainActor
final class MainAppLoginItem: LoginItemService {
    var isEnabled: Bool { SMAppService.mainApp.status == .enabled }
    var requiresApproval: Bool { SMAppService.mainApp.status == .requiresApproval }
    func register() throws { try SMAppService.mainApp.register() }
    func unregister() throws { try SMAppService.mainApp.unregister() }
}

/// What the settings remove of Touch ID (`BiometricUnlock`, a fake in the tests).
@MainActor
protocol TouchIDEntries: AnyObject {
    func remove(account: String)
    func removeAll()
}

/// The settings window's state and actions (General, Security, Accounts).
///
/// - Each change goes to `AppState.settings` and is saved at once through `save`.
/// - Lock timeout: only `lockTimeoutOptions` (no "Never"). A change calls
///   `vault.setTimeoutMinutes`. When an unlocked account's policy allows less, the window
///   shows the smallest policy limit (`policyLimitMessage`).
/// - Touch ID: off when the Mac has no biometry. Off removes every entry at once.
/// - Remove: asks for a confirmation first; then the vault, the Touch ID entry and the
///   account list.
/// - Shortcut: while the recorder records, the live shortcut is released, so the old combo
///   can be typed; it is registered again when the recording stops.
/// - Nothing here logs: no secret passes through this model.
@MainActor
final class SettingsModel: ObservableObject {
    static let lockTimeoutOptions = Settings.lockTimeoutOptions
    static let clipboardOptions = Settings.clipboardOptions

    static var removeConfirmationMessage: String {
        String(localized: "This removes the account from this Mac. The vault on the server does not change.")
    }

    @Published var selectedAccountId: String?
    @Published private(set) var startAtLogin: Bool
    /// Why "Start at login" could not change (the system's text), or the approval note.
    @Published private(set) var startAtLoginError: String?
    /// The last failed removal.
    @Published private(set) var accountError: UserFacingError?
    @Published private(set) var isTouchIDAvailable: Bool

    private let appState: AppState
    private let touchID: any TouchIDEntries
    private let loginItem: any LoginItemService
    private let biometryAvailable: @MainActor () -> Bool
    private let save: (Settings) -> Void
    private let confirmRemove: (AccountView, String) -> Bool
    private var recordingHotkey = false
    private var cancellables = Set<AnyCancellable>()

    init(
        appState: AppState,
        touchID: any TouchIDEntries,
        loginItem: any LoginItemService,
        biometryAvailable: @escaping @MainActor () -> Bool = SettingsModel.systemHasBiometry,
        save: @escaping (Settings) -> Void,
        confirmRemove: @escaping (AccountView, String) -> Bool
    ) {
        self.appState = appState
        self.touchID = touchID
        self.loginItem = loginItem
        self.biometryAvailable = biometryAvailable
        self.save = save
        self.confirmRemove = confirmRemove
        startAtLogin = loginItem.isEnabled
        isTouchIDAvailable = biometryAvailable()
        selectedAccountId = appState.accounts.first?.id
        // The view reads the settings and the accounts of `AppState`.
        appState.objectWillChange
            .sink { [weak self] _ in self?.objectWillChange.send() }
            .store(in: &cancellables)
    }

    /// True when the Mac can use Touch ID (or another biometry) now.
    static func systemHasBiometry() -> Bool {
        LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    }

    var settings: Settings { appState.settings }
    var accounts: [AccountView] { appState.accounts }
    var selectedAccount: AccountView? { accounts.first { $0.id == selectedAccountId } }

    /// The window opens again: read the states that can change outside the app.
    func refresh() {
        appState.refreshAccounts()
        isTouchIDAvailable = biometryAvailable()
        startAtLogin = loginItem.isEnabled
        if selectedAccount == nil { selectedAccountId = accounts.first?.id }
    }

    // MARK: General

    /// The recorder started (true) or stopped (false) recording.
    func hotkeyRecordingChanged(_ recording: Bool) {
        guard recording != recordingHotkey else { return }
        recordingHotkey = recording
        if recording {
            appState.unregisterHotkey()
        } else if appState.hotkeyStatus != .registered {
            appState.registerHotkey()
        }
    }

    /// Registers the recorded combo. A failure keeps the old combo (registered again) and
    /// saves nothing.
    func changeHotkey(to combo: KeyCombo) throws(HotKeyError) {
        try appState.changeHotkey(to: combo)
        save(appState.settings)
    }

    func setStartAtLogin(_ enabled: Bool) {
        startAtLoginError = nil
        do {
            if enabled {
                try loginItem.register()
            } else {
                try loginItem.unregister()
            }
        } catch {
            startAtLoginError = String(
                localized: "Start at login could not be changed: \(error.localizedDescription)")
        }
        if enabled, loginItem.requiresApproval {
            startAtLoginError = String(
                localized: "Allow QuickVault in System Settings > General > Login Items.")
        }
        startAtLogin = loginItem.isEnabled
        update { $0.startAtLogin = loginItem.isEnabled }
    }

    // MARK: Security

    func setLockTimeout(minutes: Int) {
        guard Self.lockTimeoutOptions.contains(minutes) else { return }
        appState.vault.setTimeoutMinutes(UInt32(minutes))
        update { $0.lockTimeoutMinutes = minutes }
    }

    /// The smallest policy limit of the unlocked accounts, when it is shorter than the
    /// selected timeout.
    var policyLimitMinutes: Int? {
        let limits = accounts.filter(\.unlocked)
            .compactMap { appState.vault.policyTimeoutMinutes(accountId: $0.id) }
        guard let smallest = limits.min().map(Int.init), smallest < settings.lockTimeoutMinutes else {
            return nil
        }
        return smallest
    }

    var policyLimitMessage: String? {
        policyLimitMinutes.map { String(localized: "Your organization limits this to \($0) minutes") }
    }

    func setClipboardSeconds(_ seconds: Int) {
        guard Self.clipboardOptions.contains(seconds) else { return }
        update { $0.clipboardSeconds = seconds }
    }

    var touchIDUnavailableMessage: String? {
        isTouchIDAvailable ? nil : String(localized: "Touch ID is not available on this Mac.")
    }

    func setTouchIDEnabled(_ enabled: Bool) {
        if enabled {
            guard isTouchIDAvailable else { return }
        } else {
            touchID.removeAll()
        }
        update { $0.touchIDEnabled = enabled }
    }

    // MARK: Accounts

    func addAccount() {
        appState.onAddAccount()
    }

    func lockSelected() {
        guard let account = selectedAccount, account.unlocked else { return }
        appState.lock(accountId: account.id)
    }

    func syncSelected() {
        guard let account = selectedAccount, account.unlocked else { return }
        appState.onSyncAccount(account.id)
    }

    /// Asks first; then removes the account from this Mac (its files and its Touch ID
    /// entry). The vault on the server does not change.
    func removeSelected() {
        guard let account = selectedAccount else { return }
        guard confirmRemove(account, Self.removeConfirmationMessage) else { return }
        accountError = nil
        do {
            try appState.removeAccount(accountId: account.id)
        } catch {
            accountError = error
            return
        }
        touchID.remove(account: account.id)
        selectedAccountId = accounts.first?.id
    }

    // MARK: Internals

    private func update(_ change: (inout Settings) -> Void) {
        var settings = appState.settings
        change(&settings)
        guard settings != appState.settings else { return }
        appState.settings = settings
        save(settings)
    }
}
