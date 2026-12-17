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
    /// Touch ID unlock and reprompt. The unlock window (Task 10) calls `enroll(account:)`
    /// after a master password unlock and `unlock(account:)` for a locked account.
    private(set) var biometricUnlock: BiometricUnlock?
    private var settingsObservation: AnyCancellable?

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
        // Placeholders until the later tasks: "Add Account…" and the unlock rows (Task 10),
        // "Settings…" (Task 11) do nothing yet.
        appState = state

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
        // A failure leaves the app running: the menu shows it and still opens the panel.
        state.registerHotkey()

        let controller = StatusItemController(appState: state)
        controller.install()
        statusItemController = controller
    }

    func applicationWillTerminate(_ notification: Notification) {
        // A copied value does not outlive the app: the pending clear runs now.
        clipboard?.clearPendingNow()
        // Quitting locks every account, so no key stays in memory.
        appState?.vault.lockAll()
    }

    /// The item actions of the panel: the clipboard, the reprompt window (a child of the
    /// panel), the large type window and the "Copied" note.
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
            isPasswordOpen: { promptWindow.isOpen })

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
        panel.onHide = { [weak actions] in actions?.panelDidHide() }
        itemActions = actions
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
