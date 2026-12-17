import QuickVaultCore
import XCTest
@testable import QuickVault

/// Plan 6: the panel shows at most three suggestions for an empty query, and the item
/// values load only while the detail is open.
@MainActor
final class SearchModelDetailTests: XCTestCase {
    private let alice = FakeVault.account("a1", email: "alice@example.com", unlocked: true)
    private static let safari = FillTarget(
        pid: 42, bundleId: "com.apple.Safari", appName: "Safari", browser: .safari)
    private static let page = URL(string: "https://github.com/login")!

    private struct Setup {
        let vault: FakeVault
        let state: AppState
        let clock: ManualClock
        let model: SearchModel
    }

    private func make(_ rows: [ItemRow]) -> Setup {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        vault.rows = rows
        for row in rows { vault.details[row.item] = Self.detail(row) }
        return Setup(vault: vault, state: state, clock: clock, model: model)
    }

    private static func row(
        _ id: String, kind: ItemKind = .login, reprompt: Bool = false, totp: Bool = false
    ) -> ItemRow {
        ItemRow(
            item: ItemRef(accountId: "a1", cipherId: id), accountLabel: "a1@example.com",
            kind: kind, name: "Item \(id)", subtitle: "user-\(id)", firstHost: nil,
            favorite: false, reprompt: reprompt, hasTotp: totp, contextMatch: false)
    }

    private static func detail(_ row: ItemRow) -> ItemDetail {
        let fields: [FieldView] = switch row.kind {
        case .secureNote:
            [FieldView(field: .notes, label: "Notes", sensitivity: .secret, copyable: true)]
        default:
            [
                FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
            ]
        }
        return ItemDetail(row: row, uris: [], fields: fields, viewPassword: true)
    }

    // MARK: Suggestions

    func testEmptyQueryShowsOnlyThreeSuggestions() {
        let s = make((1...7).map { Self.row("\($0)") })
        s.vault.contextMatches = ["2", "3", "4", "5", "6"]
        s.model.panelDidShow(target: Self.safari)
        XCTAssertEqual(s.model.rows.map(\.item.cipherId), ["2", "3", "4"])
        XCTAssertTrue(s.model.rows.allSatisfy(\.contextMatch))
    }

    func testEmptyQueryWithoutContextMatchShowsNoRows() {
        let s = make((1...4).map { Self.row("\($0)") })
        s.model.panelDidShow(target: nil)
        XCTAssertTrue(s.model.rows.isEmpty)
        XCTAssertNil(s.model.detail)
    }

    func testTypingShowsAllResults() {
        let s = make((1...7).map { Self.row("\($0)") })
        s.vault.contextMatches = ["2"]
        s.model.panelDidShow(target: Self.safari)
        s.model.query = "item"
        XCTAssertEqual(s.model.rows.count, 7)
    }

    func testLatePageURLDoesNotReplaceTypedResults() {
        let s = make([Self.row("github"), Self.row("other")])
        s.model.panelDidShow(target: Self.safari)
        s.model.query = "o"
        s.vault.rows = [Self.row("other")]
        s.model.query = "ot"
        s.vault.contextMatches = ["github"]
        s.vault.rows = [Self.row("github"), Self.row("other")]
        s.model.pageURLDidLoad(Self.page, for: Self.safari)
        XCTAssertEqual(s.model.rows.map(\.item.cipherId), ["other"])
    }

    // MARK: Values load only in the open detail

    func testSelectionDoesNotReadValues() {
        let s = make([Self.row("1", totp: true), Self.row("2", totp: true)])
        s.vault.totpCodes = [
            Self.row("1").item: TotpCode(code: "111111", secondsLeft: 20),
            Self.row("2").item: TotpCode(code: "222222", secondsLeft: 20),
        ]
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.select(1)
        XCTAssertEqual(s.model.detail?.row.item.cipherId, "2")
        XCTAssertTrue(s.vault.revealRequests.isEmpty)
        XCTAssertTrue(s.vault.totpRequests.isEmpty)
        XCTAssertTrue(s.model.plainValues.isEmpty)
        XCTAssertEqual(s.model.totp, .none)
        XCTAssertFalse(s.model.isDetailOpen)
    }

    func testOpenDetailReadsPlainValuesAndTotp() {
        let row = Self.row("1", totp: true)
        let s = make([row])
        s.vault.fieldValues = [row.item: [.username: "user-1"]]
        s.vault.totpCodes = [row.item: TotpCode(code: "123456", secondsLeft: 20)]
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.openDetail()
        XCTAssertTrue(s.model.isDetailOpen)
        XCTAssertEqual(s.model.plainValues, [.username: "user-1"])
        XCTAssertEqual(s.model.totp, .code(TotpCode(code: "123456", secondsLeft: 20)))
        XCTAssertEqual(s.clock.pendingCount, 1)
    }

    func testCloseDetailClearsValuesAndStopsTotp() {
        let row = Self.row("1", totp: true)
        let s = make([row])
        s.vault.fieldValues = [row.item: [.username: "user-1"]]
        s.vault.totpCodes = [row.item: TotpCode(code: "123456", secondsLeft: 20)]
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.openDetail()
        s.model.revealed[.password] = "test-value"
        s.model.closeDetail()
        XCTAssertFalse(s.model.isDetailOpen)
        XCTAssertTrue(s.model.plainValues.isEmpty)
        XCTAssertTrue(s.model.revealed.isEmpty)
        XCTAssertEqual(s.model.totp, .none)
        XCTAssertEqual(s.clock.pendingCount, 0)
    }

    func testCommandRInListOpensDetailAndRevealsPrimary() {
        let row = Self.row("1")
        let s = make([row])
        var toggled: [(ItemRef, FieldKey)] = []
        s.model.onToggleReveal = { toggled.append(($0, $1)) }
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        XCTAssertTrue(s.model.handle(.toggleReveal))
        XCTAssertTrue(s.model.isDetailOpen)
        XCTAssertEqual(toggled.map(\.1), [.password])
        XCTAssertEqual(toggled.first?.0, row.item)
        XCTAssertEqual(s.model.selectedField, 1)
    }

    func testEnterOnNoteOpensDetail() {
        let s = make([Self.row("n", kind: .secureNote)])
        var copies = 0
        s.model.onCopy = { _, _ in copies += 1 }
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.performDefaultAction()
        XCTAssertTrue(s.model.isDetailOpen)
        XCTAssertEqual(copies, 0)
    }

    func testRepromptItemDetailKeepsTotpMasked() {
        let row = Self.row("1", reprompt: true, totp: true)
        let s = make([row])
        s.vault.repromptItems = [row.item]
        s.vault.totpCodes = [row.item: TotpCode(code: "654321", secondsLeft: 5)]
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.handle(.showDetails)
        XCTAssertTrue(s.model.isDetailOpen)
        XCTAssertEqual(s.model.totp, .needsReprompt)
        XCTAssertTrue(s.model.revealed.isEmpty)
    }

    func testLockWhileDetailOpenClearsValues() {
        let row = Self.row("1", totp: true)
        let s = make([row])
        s.vault.fieldValues = [row.item: [.username: "user-1"]]
        s.vault.totpCodes = [row.item: TotpCode(code: "123456", secondsLeft: 20)]
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.openDetail()
        s.state.lockAll()
        XCTAssertTrue(s.model.plainValues.isEmpty)
        XCTAssertEqual(s.model.totp, .none)
        XCTAssertEqual(s.clock.pendingCount, 0)
        XCTAssertFalse(s.model.isDetailOpen)
        if case .allLocked = s.model.state {} else { XCTFail("state \(s.model.state)") }
    }

    func testHideClosesDetail() {
        let s = make([Self.row("1")])
        s.model.panelDidShow(target: nil)
        s.model.query = "item"
        s.model.openDetail()
        s.model.panelDidHide()
        XCTAssertFalse(s.model.isDetailOpen)
    }

    func testNewShortcutMapping() {
        XCTAssertEqual(PanelShortcut(characters: "i", modifiers: .command), .showDetails)
        XCTAssertEqual(PanelShortcut(characters: "k", modifiers: .command), .actions)
        XCTAssertEqual(PanelShortcut(characters: "/", modifiers: .command), .shortcuts)
        XCTAssertEqual(PanelShortcut(characters: "u", modifiers: .command), .unlock)
    }
}
