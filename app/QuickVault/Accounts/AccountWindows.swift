import AppKit
import QuickVaultCore
import SwiftUI

/// Opens and closes the login and unlock windows.
///
/// They are normal titled windows: opening one activates the app (unlike the panel). When
/// the last one closes and the panel is not on screen, the app that was active before is
/// activated again, so no window-less app stays active.
@MainActor
final class AccountWindows {
    /// Shows the search panel (after an unlock that started in the panel).
    var showPanel: () -> Void = {}
    var hidePanel: () -> Void = {}
    var isPanelVisible: () -> Bool = { false }

    private let appState: AppState
    private let touchID: any TouchIDUnlocking
    private let openURL: (URL) -> Void
    private var login: (window: AccountWindowController, model: LoginModel)?
    private var unlock: (window: AccountWindowController, model: UnlockModel)?
    /// The app that was active before the first window opened.
    private var previousApp: NSRunningApplication?

    init(
        appState: AppState, touchID: any TouchIDUnlocking,
        openURL: @escaping (URL) -> Void = { NSWorkspace.shared.open($0) }
    ) {
        self.appState = appState
        self.touchID = touchID
        self.openURL = openURL
    }

    var isLoginOpen: Bool { login != nil }
    var isUnlockOpen: Bool { unlock != nil }

    // MARK: Login

    /// Opens the login window: a new account, or a new session for `resume` (R3).
    func showLogin(resume: AccountView? = nil) {
        rememberPreviousApp()
        if let login, login.model.resumeAccount?.id == resume?.id {
            login.window.show()
            return
        }
        closeLogin()
        closeUnlock()
        hidePanel()
        let model = LoginModel(appState: appState, resume: resume, openURL: openURL)
        model.onFinished = { [weak self] accountId in self?.loginFinished(accountId: accountId, resumed: resume != nil) }
        let title = resume == nil ? String(localized: "Add Account") : String(localized: "Sign In Again")
        let window = AccountWindowController(title: title, rootView: LoginView(model: model))
        window.onClose = { [weak self, weak model] in
            model?.close()
            if self?.login?.model === model { self?.login = nil }
            self?.windowDidClose()
        }
        model.onClose = { [weak self, weak model] in
            if let self, self.login?.model === model { self.closeLogin() }
        }
        // Locked after the login (R20): the unlock window replaces the login window.
        model.onNeedsUnlock = { [weak self, weak model] account in
            guard let self, let model, self.login?.model === model else { return }
            let notice = model.signedInLocked ? LoginModel.signedInLockedMessage : nil
            closeLogin()
            showUnlock(account: account, notice: notice)
        }
        login = (window, model)
        window.show()
    }

    private func loginFinished(accountId: String, resumed: Bool) {
        appState.refreshAccounts()
        appState.clearAccountWarnings(accountId)
        // The login used the master password: Touch ID can be set up now.
        if appState.settings.touchIDEnabled { touchID.enroll(account: accountId) }
        // A new session: sync that account now. A new account synced in `finish` (the core
        // needs that first sync to make the account), so it does not sync again.
        if resumed { appState.onSyncAccount(accountId) }
        closeLogin()
    }

    // MARK: Unlock

    /// Opens the unlock window for `account` (`nil`: the user chooses, R15).
    func showUnlock(account: AccountView?, notice: String? = nil) {
        rememberPreviousApp()
        let reopenPanel = isPanelVisible()
        closeUnlock()
        hidePanel()
        let model = UnlockModel(appState: appState, touchID: touchID, account: account, notice: notice)
        guard model.selectedAccount != nil else { return }
        let generation = appState.lockGeneration
        model.onUnlocked = { [weak self] _ in
            guard let self else { return }
            closeUnlock()
            // A lock since the window opened (R19): the panel stays hidden.
            if reopenPanel, appState.lockGeneration == generation { showPanel() }
        }
        model.onSessionExpired = { [weak self] account in
            self?.closeUnlock()
            self?.showLogin(resume: account)
        }
        model.onRemoveAndAddAgain = { [weak self] account in self?.removeAndAddAgain(account) }
        let window = AccountWindowController(
            title: String(localized: "Unlock QuickVault"), rootView: UnlockView(model: model))
        window.onClose = { [weak self, weak model] in
            model?.close()
            if self?.unlock?.model === model { self?.unlock = nil }
            self?.windowDidClose()
        }
        unlock = (window, model)
        window.show()
    }

    // MARK: Remove and add again

    /// The key changed (spec 9): after a confirmation, the account goes from this Mac and
    /// the login window opens.
    func removeAndAddAgain(_ account: AccountView) {
        rememberPreviousApp()
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = String(localized: "Remove \(account.email) from this Mac?")
        alert.informativeText = String(
            localized: "Its local copy is deleted. Your items stay on the server. Then sign in again.")
        alert.addButton(withTitle: String(localized: "Remove and add again"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        guard alert.runModal() == .alertFirstButtonReturn else {
            windowDidClose()
            return
        }
        closeUnlock()
        do {
            try appState.removeAccount(accountId: account.id)
        } catch {
            windowDidClose()
            return
        }
        showLogin()
    }

    // MARK: Closing

    /// Closes both windows (a lock event). Their secrets go.
    func closeAll() {
        closeLogin()
        closeUnlock()
    }

    private func closeLogin() {
        guard let login else { return }
        self.login = nil
        login.model.close()
        login.window.close()
    }

    private func closeUnlock() {
        guard let unlock else { return }
        self.unlock = nil
        unlock.model.close()
        unlock.window.close()
    }

    /// The check waits one turn: a window that closes to open the next one (unlock to
    /// login) does not hide the app in between.
    private func windowDidClose() {
        Task { @MainActor [weak self] in
            guard let self, login == nil, unlock == nil, !isPanelVisible() else { return }
            if let previousApp, !previousApp.isTerminated {
                previousApp.activate()
            } else {
                NSApp.deactivate()
            }
            previousApp = nil
        }
    }

    private func rememberPreviousApp() {
        guard login == nil, unlock == nil else { return }
        let front = NSWorkspace.shared.frontmostApplication
        if front?.processIdentifier != ProcessInfo.processInfo.processIdentifier {
            previousApp = front
        }
    }
}

/// A normal titled window with a SwiftUI view.
@MainActor
final class AccountWindowController: NSObject, NSWindowDelegate {
    var onClose: () -> Void = {}
    private let window: NSWindow
    private var isClosing = false

    init(title: String, rootView: some View) {
        let hosting = NSHostingController(rootView: rootView)
        window = NSWindow(contentViewController: hosting)
        window.styleMask = [.titled, .closable]
        window.title = title
        window.isReleasedWhenClosed = false
        window.setAccessibilityLabel(title)
        super.init()
        window.delegate = self
    }

    func show() {
        NSApp.activate(ignoringOtherApps: true)
        if !window.isVisible { window.center() }
        window.makeKeyAndOrderFront(nil)
    }

    func close() {
        guard !isClosing else { return }
        window.close()
    }

    func windowWillClose(_ notification: Notification) {
        guard !isClosing else { return }
        isClosing = true
        // The SwiftUI view goes with the window, so no field keeps a secret.
        window.contentViewController = nil
        onClose()
    }
}
