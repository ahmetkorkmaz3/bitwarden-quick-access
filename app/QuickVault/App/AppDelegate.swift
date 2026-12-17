import AppKit
import Combine

/// Starts the app: opens the store, builds `AppState` and puts the item in the menu bar.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private(set) var appState: AppState?
    private var statusItemController: StatusItemController?
    private var panelController: PanelController?
    private var clipboard: Clipboard?
    private var itemActions: ItemActions?
    private var fillController: FillController?
    /// Touch ID unlock and reprompt. The unlock window (Task 10) calls `enroll(account:)`
    /// after a master password unlock and `unlock(account:)` for a locked account.
    private(set) var biometricUnlock: BiometricUnlock?
    private var settingsObservation: AnyCancellable?
    private var accountWindows: AccountWindows?
    private var lockMonitor: LockMonitor?
    private var syncScheduler: SyncScheduler?
    /// `nil` while `SUPublicEDKey` is empty. Never created under XCTest.
    private var updater: (any AppUpdating)?
    private var settingsWindow: SettingsWindowController?
    /// Shared by the account windows and the settings window: the app gives the focus back
    /// only when none of them (and not the panel) is on screen.
    private let windowActivation = WindowActivation()

    func applicationDidFinishLaunching(_ notification: Notification) {
        // The unit tests run inside the app (hosted tests). They build their own state with a
        // fake vault: the real store and the menu bar item stay closed.
        guard !Self.isRunningUnitTests else { return }

        let settings = Settings.load(from: .standard)
        let vault: VaultService
        do {
            vault = try VaultService(rootDirectory: VaultService.defaultStoreDirectory())
        } catch {
            showFatalStoreError()
            return
        }
        vault.setTimeoutMinutes(UInt32(clamping: settings.lockTimeoutMinutes))

        let state = AppState(vault: vault, settings: settings)
        state.refreshAccounts()
        appState = state
        updater = AppUpdaterFactory.make(isRunningUnitTests: Self.isRunningUnitTests)

        // The panel is made now and kept hidden, so the shortcut only has to show it.
        let panel = PanelController(appState: state)
        panelController = panel
        state.onOpenPanel = { [weak panel] in panel?.toggle() }
        state.onHotkey = { [weak panel] in panel?.toggle() }
        let biometric = BiometricUnlock(vault: vault, settings: { [weak state] in state?.settings ?? Settings() })
        biometricUnlock = biometric
        // Touch ID off in the settings removes every entry at once.
        settingsObservation = state.$settings.sink { [weak biometric] settings in
            biometric?.settingsDidChange(settings)
        }
        installItemActions(state: state, panel: panel, biometric: biometric)
        installAccounts(state: state, panel: panel, biometric: biometric)
        installSettings(state: state, panel: panel, biometric: biometric)
        // A failure leaves the app running: the menu shows it and still opens the panel.
        state.registerHotkey()

        let controller = StatusItemController(appState: state, updater: updater)
        controller.install()
        statusItemController = controller

        // First launch (no account): the login window opens. With locked accounts the
        // shortcut opens the panel, which shows the unlock rows.
        if state.accounts.isEmpty { accountWindows?.showLogin() }
    }

    func applicationWillTerminate(_ notification: Notification) {
        // A copied value does not outlive the app: the pending clear runs now.
        clipboard?.clearPendingNow()
        // Quitting locks every account, so no key stays in memory.
        appState?.vault.lockAll()
    }

    /// The item actions of the panel: the clipboard, the reprompt window (a child of the
    /// panel), the large type window, the "Copied" note and the fill (Plan 4).
    private func installItemActions(state: AppState, panel: PanelController, biometric: any BiometricVerifier) {
        let clipboard = Clipboard(pasteboard: .general, clock: SystemClock())
        self.clipboard = clipboard

        let promptWindow = RepromptWindowController()
        promptWindow.onClose = { [weak panel] lostKey in panel?.auxiliaryWindowDidClose(lostKey: lostKey) }
        let reprompt = RepromptPrompt(
            settings: { [weak state] in state?.settings ?? Settings() },
            biometric: biometric,
            askPassword: { [weak state, weak panel] accountId in
                guard let state, let panel else { return false }
                let email = state.accounts.first { $0.id == accountId }?.email ?? ""
                return await promptWindow.ask(email: email, parent: panel.panel) { [weak state] password in
                    guard let state else { return .other }
                    do {
                        try await state.vault.verifyPassword(accountId: accountId, password: password)
                        return nil
                    } catch {
                        return UserFacingError(any: error)
                    }
                }
            },
            cancelPassword: { promptWindow.cancel() },
            isPasswordOpen: { promptWindow.isOpen },
            // The system Touch ID dialog had the keyboard: the panel takes it back (I-1).
            onBiometricEnd: { [weak panel] in panel?.auxiliaryWindowDidClose(lostKey: false) })
        // While the reprompt runs (the Touch ID dialog of the system, the password window), a
        // loss of the keyboard does not hide the panel: the hide would cancel the reprompt.
        panel.isAuxiliaryBusy = { [weak reprompt] in reprompt?.isOpen ?? false }

        let largeType = LargeTypeController()
        largeType.onClose = { [weak panel] lostKey in panel?.auxiliaryWindowDidClose(lostKey: lostKey) }

        let hud = CopiedHUD()
        let actions = ItemActions(
            appState: state, model: panel.content, clipboard: clipboard,
            reprompt: reprompt, largeType: largeType,
            closePanel: { [weak panel] in panel?.hide() },
            restorePanel: { [weak panel] in panel?.auxiliaryWindowDidClose(lostKey: false) },
            showCopied: { [weak panel] in
                guard let panel else { return }
                hud.show(near: panel.panel.frame)
            })
        actions.connectHooks()
        itemActions = actions

        // The fill: its site prompt is a child of the panel, like the reprompt window (R11).
        let confirmPrompt = FillConfirmPrompt(parent: { [weak panel] in panel?.panel })
        confirmPrompt.onClose = { [weak panel] lostKey in panel?.auxiliaryWindowDidClose(lostKey: lostKey) }
        let fill = FillController(
            appState: state, actions: actions, model: panel.content, clipboard: clipboard,
            driver: SystemFillDriver(), accessibility: SystemAccessibility(),
            contextReader: panel.contextReader, confirmer: confirmPrompt,
            frontmost: SystemFrontmost(),
            hidePanel: { [weak panel] in panel?.hide() },
            isPanelVisible: { [weak panel] in panel?.isVisible ?? false },
            showMessage: { message in
                guard let screen = NSScreen.main ?? NSScreen.screens.first else { return }
                hud.show(message, near: screen.frame)
            })
        fill.isPanelKey = { [weak panel] in panel?.panel.isKeyWindow ?? false }
        panel.content.onFill = { [weak fill] item, mode, target in
            fill?.start(item, mode: mode, target: target)
        }
        fillController = fill

        panel.onHide = { [weak actions] in
            actions?.panelDidHide()
            confirmPrompt.cancel()
        }
    }

    /// The login and unlock windows, the lock events and the background sync (Task 10).
    private func installAccounts(state: AppState, panel: PanelController, biometric: BiometricUnlock) {
        windowActivation.isPanelVisible = { [weak panel] in panel?.isVisible ?? false }
        let windows = AccountWindows(appState: state, touchID: biometric, activation: windowActivation)
        windows.showPanel = { [weak panel] in panel?.show() }
        windows.hidePanel = { [weak panel] in panel?.hide() }
        windows.isPanelVisible = { [weak panel] in panel?.isVisible ?? false }
        accountWindows = windows
        state.onAddAccount = { [weak windows] in windows?.showLogin() }
        state.onUnlockRequested = { [weak windows] account in windows?.showUnlock(account: account) }
        state.onSignInAgain = { [weak windows] account in windows?.showLogin(resume: account) }
        state.onRemoveAndAddAgain = { [weak windows] account in windows?.removeAndAddAgain(account) }
        // With every account locked, the panel unlocks inside itself (Plan 6). The unlock
        // window stays for the requests from the menu bar and the login.
        // The model holds `state` already (`SearchModel.appState`): no new cycle.
        panel.content.makeUnlockModel = { [weak windows] account in
            let model = UnlockModel(appState: state, touchID: biometric, account: account)
            model.onSessionExpired = { account in windows?.showLogin(resume: account) }
            model.onRemoveAndAddAgain = { account in windows?.removeAndAddAgain(account) }
            return model
        }
        state.onAccountRemoved = { [weak biometric, weak windows] accountId in
            biometric?.remove(account: accountId)
            windows?.accountRemoved(accountId)
        }

        let clock = SystemClock()
        let monitor = LockMonitor(appState: state, searchModel: panel.content, clock: clock)
        monitor.onLock = { [weak panel, weak windows] in
            panel?.hide()
            windows?.closeAll()
        }
        // A policy log-out: the Touch ID entry goes, so the next unlock needs the password.
        monitor.onLoggedOut = { [weak biometric] accountId in biometric?.remove(account: accountId) }
        monitor.start()
        lockMonitor = monitor
        // Each panel show runs the idle check before it restarts the timers (M-1).
        panel.idleCheck = { [weak monitor] in monitor?.tick() }

        let scheduler = SyncScheduler(appState: state, clock: clock)
        scheduler.start()
        syncScheduler = scheduler
    }

    /// The settings window (Task 11): the menu's "Settings…" opens it.
    private func installSettings(state: AppState, panel: PanelController, biometric: BiometricUnlock) {
        let loginItem = MainAppLoginItem()
        let updater = self.updater
        // No cycle: the state holds the window weakly (`onOpenSettings`).
        let window = SettingsWindowController(activation: windowActivation) {
            SettingsModel(
                appState: state, touchID: biometric, loginItem: loginItem, updater: updater,
                save: { $0.save(to: .standard) },
                confirmRemove: { account, message in
                    SettingsWindowController.confirmRemove(account: account, message: message)
                })
        }
        settingsWindow = window
        state.onOpenSettings = { [weak window, weak panel] in
            panel?.hide()
            window?.show()
        }
    }

    private static var isRunningUnitTests: Bool {
        let environment = ProcessInfo.processInfo.environment
        return environment["XCTestConfigurationFilePath"] != nil
            || environment["XCTestBundlePath"] != nil
            || environment["XCTestSessionIdentifier"] != nil
    }

    private func showFatalStoreError() {
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = String(localized: "QuickVault could not open its data folder.")
        alert.addButton(withTitle: String(localized: "Quit"))
        NSApp.activate(ignoringOtherApps: true)
        alert.runModal()
        NSApp.terminate(nil)
    }
}
