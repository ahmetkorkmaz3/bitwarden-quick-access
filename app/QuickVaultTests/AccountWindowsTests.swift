import AppKit
import XCTest
@testable import QuickVault

/// The login and unlock windows: what opens for "Sign in again" and the unlock. The
/// activation calls are injected: the tests do not activate the test host.
@MainActor
final class AccountWindowsTests: XCTestCase {
    private var vault: FakeVault!
    private var state: AppState!
    private var activations = 0
    private var panelHides = 0
    private var windows: AccountWindows!

    override func setUp() async throws {
        vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "one@example.test", unlocked: false),
            FakeVault.account("a2", email: "two@example.test", unlocked: true),
        ])
        vault.unlockPasswords = ["a1": "test-password"]
        state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        activations = 0
        panelHides = 0
        let activation = WindowActivation(
            hasVisibleOwnWindow: { false },
            activateApp: { [unowned self] in activations += 1 },
            restore: { _ in },
            frontmostApp: { nil })
        windows = AccountWindows(appState: state, touchID: FakeTouchID(), activation: activation, openURL: { _ in })
        windows.hidePanel = { [unowned self] in panelHides += 1 }
    }

    override func tearDown() async throws {
        windows.closeAll()
    }

    /// I-2: "Sign in again" for a locked account opens the unlock window first (a resume
    /// needs an open account). After the unlock, the resume login opens.
    func testSignInAgainForLockedAccountUnlocksFirst() async throws {
        windows.showLogin(resume: state.accounts[0])

        XCTAssertFalse(windows.isLoginOpen, "No login for a locked account")
        XCTAssertTrue(windows.isUnlockOpen)
        let unlock = try XCTUnwrap(windows.unlockModel)
        XCTAssertEqual(unlock.selectedAccountId, "a1")
        XCTAssertEqual(unlock.notice, AccountWindows.unlockToSignInAgainMessage)

        unlock.password = "test-password"
        await unlock.unlock()

        XCTAssertFalse(windows.isUnlockOpen)
        XCTAssertTrue(windows.isLoginOpen, "The resume login follows the unlock")
        XCTAssertEqual(windows.loginModel?.resumeAccount?.id, "a1")

        // An open account: the resume login opens at once.
        windows.closeAll()
        windows.showLogin(resume: state.accounts[1])
        XCTAssertTrue(windows.isLoginOpen)
        XCTAssertFalse(windows.isUnlockOpen)
        XCTAssertEqual(windows.loginModel?.resumeAccount?.id, "a2")
    }

    /// M-3: with no account to unlock, no window opens, so the app is not activated and
    /// the panel stays.
    func testShowUnlockWithoutAccountDoesNotActivateApp() {
        vault.accountList[0].unlocked = true
        state.refreshAccounts()

        windows.showUnlock(account: nil)

        XCTAssertFalse(windows.isUnlockOpen)
        XCTAssertEqual(activations, 0, "No active app without a window")
        XCTAssertEqual(panelHides, 0)

        // With a locked account the window opens and the app is activated.
        vault.accountList[0].unlocked = false
        state.refreshAccounts()
        windows.showUnlock(account: nil)
        XCTAssertTrue(windows.isUnlockOpen)
        XCTAssertEqual(activations, 1)
    }

    /// Plan 3 gap: `afterUnlock` belongs to the account the window was opened for. The user
    /// picks another account in the chooser and unlocks it: only the panel behavior runs.
    func testAfterUnlockRunsOnlyForItsAccount() async throws {
        vault.accountList.append(FakeVault.account("a3", email: "three@example.test", unlocked: false))
        vault.unlockPasswords["a3"] = "other-password"
        state.refreshAccounts()
        var afterUnlockRuns = 0
        var panelShows = 0
        windows.isPanelVisible = { true }
        windows.showPanel = { panelShows += 1 }

        windows.showUnlock(account: state.accounts[0], afterUnlock: { afterUnlockRuns += 1 })
        let unlock = try XCTUnwrap(windows.unlockModel)
        unlock.selectedAccountId = "a3"
        unlock.password = "other-password"
        await unlock.unlock()

        XCTAssertEqual(afterUnlockRuns, 0, "afterUnlock is for the account it was opened for")
        XCTAssertEqual(panelShows, 1, "The panel behavior runs")

        // The same account: afterUnlock runs and the panel does not show.
        windows.showUnlock(account: state.accounts[0], afterUnlock: { afterUnlockRuns += 1 })
        let again = try XCTUnwrap(windows.unlockModel)
        again.password = "test-password"
        await again.unlock()
        XCTAssertEqual(afterUnlockRuns, 1)
        XCTAssertEqual(panelShows, 1)
    }
}
