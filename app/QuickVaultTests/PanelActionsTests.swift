import QuickVaultCore
import XCTest
@testable import QuickVault

/// Plan 6: the ⌘K action menu, the row hint and the shortcut list of the panel.
@MainActor
final class PanelActionsTests: XCTestCase {
    private let alice = FakeVault.account("a1", email: "alice@example.com", unlocked: true)
    private static let target = FillTarget(
        pid: 77, bundleId: "com.apple.Safari", appName: "Safari", browser: .safari)

    private struct Setup {
        let vault: FakeVault
        let state: AppState
        let model: SearchModel
        var copies: () -> [FieldKey]
        var fills: () -> [FillMode]
        var totpCopies: () -> Int
    }

    private static func row(_ id: String, kind: ItemKind = .login, totp: Bool = false) -> ItemRow {
        ItemRow(
            item: ItemRef(accountId: "a1", cipherId: id), accountLabel: "a1@example.com",
            kind: kind, name: "Item \(id)", subtitle: "user-\(id)", firstHost: nil,
            favorite: false, reprompt: false, hasTotp: totp, contextMatch: false)
    }

    private static func detail(_ row: ItemRow, uris: [String] = []) -> ItemDetail {
        let fields: [FieldView] = switch row.kind {
        case .secureNote:
            [FieldView(field: .notes, label: "Notes", sensitivity: .secret, copyable: true)]
        default:
            [
                FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
            ]
        }
        return ItemDetail(
            row: row,
            uris: uris.enumerated().map { UriView(index: UInt32($0.offset), uri: $0.element, host: nil) },
            fields: fields, viewPassword: true)
    }

    private func make(_ row: ItemRow, uris: [String] = [], target: FillTarget? = nil) -> Setup {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let model = SearchModel(appState: state, clock: ManualClock())
        vault.rows = [row, Self.row("other")]
        vault.details = [row.item: Self.detail(row, uris: uris), Self.row("other").item: Self.detail(Self.row("other"))]
        var copies: [FieldKey] = []
        var fills: [FillMode] = []
        var totpCopies = 0
        model.onCopy = { _, field in copies.append(field) }
        model.onFill = { _, mode, _ in fills.append(mode) }
        model.onCopyTOTP = { _ in totpCopies += 1 }
        model.panelDidShow(target: target)
        model.query = "item"
        return Setup(
            vault: vault, state: state, model: model, copies: { copies }, fills: { fills },
            totpCopies: { totpCopies })
    }

    func testLoginActionsWithoutTarget() {
        let s = make(Self.row("1", totp: true), uris: ["https://github.com"])
        XCTAssertEqual(s.model.actions.map(\.kind), [
            .copyDefault, .copyUsername, .copyTOTP, .showDetails, .largeType, .openURL,
        ])
        XCTAssertEqual(s.model.actions.first?.title, String(localized: "Copy password"))
        XCTAssertEqual(s.model.actions.first?.keys, "↩")
        XCTAssertEqual(s.model.actions.map(\.keys), ["↩", "⇧⌘C", "⌥⌘C", "⌘I", "⌘L", "⌘O"])
    }

    func testLoginActionsWithTarget() {
        let s = make(Self.row("1", totp: true), target: Self.target)
        XCTAssertEqual(Array(s.model.actions.map(\.kind).prefix(4)), [
            .fill, .fillAndSubmit, .fillTOTP, .copyPrimary,
        ])
        XCTAssertFalse(s.model.actions.contains { $0.kind == .copyDefault })
    }

    func testNoteActionsStartWithShowDetails() {
        let s = make(Self.row("n", kind: .secureNote))
        XCTAssertEqual(s.model.actions.first?.kind, .showDetails)
        XCTAssertEqual(s.model.actions.first?.keys, "↩")
        XCTAssertTrue(s.model.actions.contains { $0.kind == .copyPrimary && $0.keys == "⌘C" })
        XCTAssertEqual(s.model.rowHint, "↩ " + String(localized: "Show details"))
    }

    func testActionMenuArrowsAndEnter() {
        let s = make(Self.row("1", totp: true))
        XCTAssertTrue(s.model.handle(.actions))
        XCTAssertEqual(s.model.overlay, .actions)
        XCTAssertEqual(s.model.actionSelection, 0)
        s.model.moveDown()
        XCTAssertEqual(s.model.actionSelection, 1)
        XCTAssertEqual(s.model.selection, 0, "The arrows move in the menu, not in the list")
        s.model.performDefaultAction()
        XCTAssertEqual(s.copies(), [.username])
        XCTAssertEqual(s.model.overlay, .none)
    }

    func testMenuShowDetailsOpensDetail() {
        let s = make(Self.row("1"))
        s.model.showActions()
        s.model.performAction(.showDetails)
        XCTAssertTrue(s.model.isDetailOpen)
        XCTAssertEqual(s.model.overlay, .none)
    }

    func testEscapeClosesOverlayThenDetailThenPanel() {
        let s = make(Self.row("1"))
        s.model.openDetail()
        // The action menu does not open over the detail (final review): the shortcut
        // list does.
        s.model.showShortcuts()
        XCTAssertTrue(s.model.handleEscape())
        XCTAssertEqual(s.model.overlay, .none)
        XCTAssertTrue(s.model.isDetailOpen)
        XCTAssertTrue(s.model.handleEscape())
        XCTAssertFalse(s.model.isDetailOpen)
        XCTAssertFalse(s.model.handleEscape())
    }

    func testTypingClosesOverlay() {
        let s = make(Self.row("1"))
        s.model.showActions()
        s.model.query = "items"
        XCTAssertEqual(s.model.overlay, .none)
        s.model.showShortcuts()
        s.model.query = "item"
        XCTAssertEqual(s.model.overlay, .none)
    }

    func testLockWhileActionsOpenClosesMenu() {
        let s = make(Self.row("1"))
        s.model.showActions()
        s.state.lockAll()
        XCTAssertEqual(s.model.overlay, .none)
        XCTAssertTrue(s.model.actions.isEmpty)
    }

    func testShortcutsWorkWithoutSelection() {
        let vault = FakeVault(accounts: [])
        let state = AppState(vault: vault, settings: Settings())
        let model = SearchModel(appState: state)
        XCTAssertTrue(model.handle(.shortcuts))
        XCTAssertEqual(model.overlay, .shortcuts)
        XCTAssertTrue(model.handleEscape())
        XCTAssertEqual(model.overlay, .none)
    }

    func testShortcutEntriesCoverEveryPanelShortcut() {
        let keys = Set(SearchModel.shortcutEntries.map(\.keys))
        for shortcut in PanelShortcut.allCases {
            XCTAssertTrue(keys.contains(shortcut.keys), "\(shortcut)")
        }
        XCTAssertTrue(keys.contains("↩"))
        XCTAssertTrue(keys.contains("esc"))
    }
}
