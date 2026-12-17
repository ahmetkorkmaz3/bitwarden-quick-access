import QuickVaultCore
import XCTest
@testable import QuickVault

/// Plan 6: the panel unlocks inside itself when every account is locked.
@MainActor
final class PanelUnlockTests: XCTestCase {
    private struct Setup {
        let vault: FakeVault
        let state: AppState
        let model: SearchModel
        let touchID: FakeTouchID
    }

    private func make(unlocked: [Bool], factory: Bool = true) -> Setup {
        let accounts = unlocked.enumerated().map { index, open in
            FakeVault.account("a\(index + 1)", email: "user\(index + 1)@example.com", unlocked: open)
        }
        let vault = FakeVault(accounts: accounts)
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let model = SearchModel(appState: state, clock: ManualClock())
        let touchID = FakeTouchID()
        if factory {
            model.makeUnlockModel = { account in
                UnlockModel(appState: state, touchID: touchID, account: account)
            }
        }
        return Setup(vault: vault, state: state, model: model, touchID: touchID)
    }

    func testAllLockedBuildsInlineUnlock() {
        let s = make(unlocked: [false])
        XCTAssertNil(s.model.unlock, "Nothing is built while the panel is hidden")
        s.model.panelDidShow(target: nil)
        XCTAssertEqual(s.model.unlock?.selectedAccountId, "a1")
    }

    func testInlineUnlockSuccessReturnsToSearch() {
        let s = make(unlocked: [false])
        var finished = 0
        s.model.onUnlockFinished = { finished += 1 }
        s.model.panelDidShow(target: nil)
        let unlock = try? XCTUnwrap(s.model.unlock)
        s.vault.accountList[0].unlocked = true
        s.state.refreshAccounts()
        unlock?.onUnlocked("a1")
        XCTAssertNil(s.model.unlock)
        XCTAssertEqual(s.model.state, .ready)
        XCTAssertEqual(finished, 1)
    }

    func testCommandUOpensUnlockForLockedAccount() {
        let s = make(unlocked: [true, false])
        s.model.panelDidShow(target: nil)
        XCTAssertNil(s.model.unlock, "One account is open: the panel searches")
        XCTAssertTrue(s.model.handle(.unlock))
        XCTAssertEqual(s.model.unlock?.selectedAccountId, "a2")
        XCTAssertTrue(s.model.handleEscape())
        XCTAssertNil(s.model.unlock)
    }

    func testCommandUWithoutLockedAccountDoesNothing() {
        let s = make(unlocked: [true])
        s.model.panelDidShow(target: nil)
        XCTAssertFalse(s.model.handle(.unlock))
        XCTAssertNil(s.model.unlock)
    }

    func testHideClosesInlineUnlock() {
        let s = make(unlocked: [false])
        s.model.panelDidShow(target: nil)
        let unlock = s.model.unlock
        unlock?.password = "typed"
        s.model.panelDidHide()
        XCTAssertNil(s.model.unlock)
        XCTAssertEqual(unlock?.password, "", "The typed password is emptied")
    }

    func testLockWhileSearchingShowsInlineUnlock() {
        let s = make(unlocked: [true])
        s.model.panelDidShow(target: nil)
        XCTAssertNil(s.model.unlock)
        s.state.lockAll()
        XCTAssertNotNil(s.model.unlock)
    }

    func testWithoutFactoryEnterStillOpensUnlockWindow() {
        let s = make(unlocked: [false], factory: false)
        var requested: [String?] = []
        s.model.onUnlockRequested = { requested.append($0?.id) }
        s.model.panelDidShow(target: nil)
        XCTAssertNil(s.model.unlock)
        s.model.performDefaultAction()
        XCTAssertEqual(requested, ["a1"])
    }
}
