import Combine
import QuickVaultCore
import XCTest
@testable import QuickVault

/// Plan 6 final review: the keyboard does not act on a hidden state.
@MainActor
final class ReviewFixTests: XCTestCase {
    private struct Setup {
        let vault: FakeVault
        let state: AppState
        let model: SearchModel
        let touchID: FakeTouchID
    }

    private static let safari = FillTarget(
        pid: 12, bundleId: "com.apple.Safari", appName: "Safari", browser: .safari)

    private static func row(_ id: String, totp: Bool = false) -> ItemRow {
        ItemRow(
            item: ItemRef(accountId: "a1", cipherId: id), accountLabel: "a1@example.com",
            kind: .login, name: "Item \(id)", subtitle: "user-\(id)", firstHost: nil,
            favorite: false, reprompt: false, hasTotp: totp, contextMatch: false)
    }

    private func make(unlocked: [Bool] = [true, false], withDetail: Bool = true) -> Setup {
        let accounts = unlocked.enumerated().map { index, open in
            FakeVault.account("a\(index + 1)", email: "user\(index + 1)@example.com", unlocked: open)
        }
        let vault = FakeVault(accounts: accounts)
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let model = SearchModel(appState: state, clock: ManualClock())
        let touchID = FakeTouchID()
        model.makeUnlockModel = { UnlockModel(appState: state, touchID: touchID, account: $0) }
        let row = Self.row("1", totp: true)
        vault.rows = [row]
        if withDetail {
            vault.details[row.item] = ItemDetail(
                row: row, uris: [],
                fields: [
                    FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                    FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
                ],
                viewPassword: true)
            vault.fieldValues[row.item] = [.username: "user-1"]
            vault.totpCodes[row.item] = TotpCode(code: "123456", secondsLeft: 20)
        }
        return Setup(vault: vault, state: state, model: model, touchID: touchID)
    }

    func testCommandKInOpenDetailDoesNothing() {
        let s = make()
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.openDetail()
        XCTAssertFalse(s.model.handle(.actions))
        XCTAssertEqual(s.model.overlay, .none)
    }

    func testItemShortcutsDoNothingWhileUnlockShows() {
        let s = make()
        var copies = 0
        s.model.onCopy = { _, _ in copies += 1 }
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        XCTAssertTrue(s.model.handle(.unlock))
        for shortcut in [PanelShortcut.copyPrimary, .copyUsername, .largeType, .toggleReveal, .showDetails, .actions] {
            XCTAssertFalse(s.model.handle(shortcut), "\(shortcut)")
        }
        XCTAssertEqual(copies, 0)
        XCTAssertFalse(s.model.isDetailOpen)
    }

    func testCommandUFromDetailClearsValues() {
        let s = make()
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.openDetail()
        XCTAssertFalse(s.model.plainValues.isEmpty)
        s.model.handle(.unlock)
        XCTAssertFalse(s.model.isDetailOpen)
        XCTAssertTrue(s.model.plainValues.isEmpty)
        XCTAssertEqual(s.model.totp, .none)
    }

    func testFailedTouchIDEndsAttempt() async throws {
        let s = make(unlocked: [false])
        s.touchID.entries = ["a1"]
        s.touchID.unlockOutcome = .cancelled
        var ended = 0
        s.model.onUnlockAttemptEnded = { ended += 1 }
        s.model.panelDidShow(target: nil)
        let unlock = try XCTUnwrap(s.model.unlock)
        await unlock.unlockWithTouchID()
        XCTAssertEqual(ended, 1)
        XCTAssertNotNil(s.model.unlock)
    }

    func testLatePageURLDoesNotCloseOpenDetail() {
        let s = make()
        s.vault.contextMatches = ["1"]
        s.model.panelDidShow(target: Self.safari)
        s.model.openDetail()
        s.model.pageURLDidLoad(URL(string: "https://example.com")!, for: Self.safari)
        XCTAssertTrue(s.model.isDetailOpen)
        s.model.closeDetail()
        s.model.showActions()
        s.model.pageURLDidLoad(URL(string: "https://example.com/2")!, for: Self.safari)
        XCTAssertEqual(s.model.overlay, .actions)
    }

    func testEnterOnItemThatFailsToLoadShowsTheError() {
        let s = make(withDetail: false)
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        XCTAssertTrue(s.model.detailLoadFailed)
        s.model.performDefaultAction()
        XCTAssertTrue(s.model.isDetailOpen)
    }
}
