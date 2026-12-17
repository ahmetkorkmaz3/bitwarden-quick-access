import AppKit
import XCTest
@testable import QuickVault

/// When the app gives the focus back. The activation calls are injected: the tests do not
/// activate or deactivate the test host.
@MainActor
final class WindowActivationTests: XCTestCase {
    private var vault: FakeVault!
    private var state: AppState!
    private var restores = 0
    private var activations = 0
    /// Stands for the settings window: on screen or not.
    private var settingsOpen = false
    private var activation: WindowActivation!

    override func setUp() async throws {
        vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "one@example.test", unlocked: false),
            FakeVault.account("a2", email: "two@example.test", unlocked: true),
        ])
        state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        restores = 0
        activations = 0
        settingsOpen = false
        // The account windows of the test are closed when the check runs, so only the
        // "settings" stand-in counts.
        activation = WindowActivation(
            hasVisibleOwnWindow: { [unowned self] in settingsOpen },
            activateApp: { [unowned self] in activations += 1 },
            restore: { [unowned self] _ in restores += 1 },
            frontmostApp: { nil })
    }

    private func makeWindows() -> AccountWindows {
        AccountWindows(appState: state, touchID: FakeTouchID(), activation: activation, openURL: { _ in })
    }

    func testClosingLoginFromSettingsKeepsAppActive() async {
        let windows = makeWindows()
        settingsOpen = true
        // "Add Account…" in the settings opens the login window.
        windows.showLogin()
        XCTAssertEqual(activations, 1)
        windows.closeAll()
        await activation.pendingCheck?.value
        XCTAssertEqual(restores, 0, "The settings window stays open: the app stays active")

        settingsOpen = false
        windows.showLogin()
        windows.closeAll()
        await activation.pendingCheck?.value
        XCTAssertEqual(restores, 1, "No own window left: the focus goes back")
    }

    func testVisiblePanelKeepsAppActive() async {
        activation.isPanelVisible = { true }
        let windows = makeWindows()
        windows.showLogin()
        windows.closeAll()
        await activation.pendingCheck?.value
        XCTAssertEqual(restores, 0)
    }

    func testOwnWindowCheckCountsTitledWindowsOnly() {
        let titled = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 100, height: 100),
            styleMask: [.titled, .closable], backing: .buffered, defer: true)
        titled.isReleasedWhenClosed = false
        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 100, height: 100),
            styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        let borderless = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 100, height: 100),
            styleMask: [.borderless], backing: .buffered, defer: true)
        borderless.isReleasedWhenClosed = false
        defer {
            titled.close()
            panel.close()
            borderless.close()
        }

        XCTAssertFalse(WindowActivation.hasVisibleOwnWindow(in: [titled, panel, borderless]), "Nothing on screen")
        panel.orderFront(nil)
        borderless.orderFront(nil)
        XCTAssertFalse(WindowActivation.hasVisibleOwnWindow(in: [titled, panel, borderless]), "Panels and HUDs do not count")
        titled.orderFront(nil)
        XCTAssertTrue(WindowActivation.hasVisibleOwnWindow(in: [titled, panel, borderless]))
    }

    // MARK: Account removal

    func testRemovingAccountClosesItsUnlockWindow() {
        let windows = makeWindows()
        windows.showUnlock(account: state.accounts[0])
        XCTAssertTrue(windows.isUnlockOpen)

        windows.accountRemoved("a2")
        XCTAssertTrue(windows.isUnlockOpen, "Another account: the window stays")
        windows.accountRemoved("a1")
        XCTAssertFalse(windows.isUnlockOpen)
    }

    func testRemovingAccountClosesItsSignInAgainWindow() {
        let windows = makeWindows()
        windows.showLogin(resume: state.accounts[1])
        XCTAssertTrue(windows.isLoginOpen)

        windows.accountRemoved("a2")
        XCTAssertFalse(windows.isLoginOpen)
    }
}
