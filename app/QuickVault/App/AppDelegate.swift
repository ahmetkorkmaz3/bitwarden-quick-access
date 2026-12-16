import AppKit

/// Starts the app: opens the store, builds `AppState` and puts the item in the menu bar.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private(set) var appState: AppState?
    private var statusItemController: StatusItemController?
    private var panelController: PanelController?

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
        // A failure leaves the app running: the menu shows it and still opens the panel.
        state.registerHotkey()

        let controller = StatusItemController(appState: state)
        controller.install()
        statusItemController = controller
    }

    func applicationWillTerminate(_ notification: Notification) {
        // Quitting locks every account, so no key stays in memory.
        appState?.vault.lockAll()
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
