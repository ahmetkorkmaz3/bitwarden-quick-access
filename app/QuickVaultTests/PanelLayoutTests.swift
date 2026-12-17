import QuickVaultCore
import XCTest
@testable import QuickVault

/// Plan 6: the panel is as high as its content (spec 7.2).
@MainActor
final class PanelLayoutTests: XCTestCase {
    private func make(accounts: [AccountView], rows: [ItemRow] = []) -> (FakeVault, SearchModel) {
        let vault = FakeVault(accounts: accounts)
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let model = SearchModel(appState: state, clock: ManualClock())
        vault.rows = rows
        for row in rows {
            vault.details[row.item] = ItemDetail(row: row, uris: [], fields: [], viewPassword: true)
        }
        return (vault, model)
    }

    private static func row(_ id: String) -> ItemRow {
        ItemRow(
            item: ItemRef(accountId: "a1", cipherId: id), accountLabel: "a1@example.com",
            kind: .login, name: "Item \(id)", subtitle: nil, firstHost: nil,
            favorite: false, reprompt: false, hasTotp: false, contextMatch: false)
    }

    private let open = FakeVault.account("a1", email: "alice@example.com", unlocked: true)
    private let bar = SearchPanel.barHeight
    private let divider: CGFloat = 1

    func testEmptyQueryWithoutSuggestionsIsOnlyTheBar() {
        let (_, model) = make(accounts: [open], rows: [Self.row("1")])
        model.panelDidShow(target: nil)
        XCTAssertEqual(model.preferredHeight, bar)
    }

    func testSuggestionsAddHeaderAndRows() {
        let (vault, model) = make(accounts: [open], rows: [Self.row("1"), Self.row("2")])
        vault.contextMatches = ["1", "2"]
        model.panelDidShow(target: nil)
        XCTAssertEqual(
            model.preferredHeight,
            bar + divider + SearchPanel.sectionHeaderHeight + 2 * SearchPanel.rowHeight + SearchPanel.listPadding)
    }

    func testListShowsAtMostEightRows() {
        let (_, model) = make(accounts: [open], rows: (1...20).map { Self.row("\($0)") })
        model.query = "item"
        XCTAssertEqual(
            model.preferredHeight,
            bar + divider + CGFloat(SearchPanel.maxVisibleRows) * SearchPanel.rowHeight + SearchPanel.listPadding)
    }

    func testNoResultsHasFixedHeight() {
        let (_, model) = make(accounts: [open])
        model.query = "zzz"
        XCTAssertEqual(model.preferredHeight, bar + divider + SearchPanel.noResultsHeight)
    }

    func testDetailShortcutsAndStatesHaveFixedHeights() {
        let (_, model) = make(accounts: [open], rows: [Self.row("1")])
        model.query = "item"
        model.openDetail()
        XCTAssertEqual(model.preferredHeight, bar + divider + SearchPanel.detailHeight)
        model.closeDetail()
        model.showShortcuts()
        XCTAssertEqual(model.preferredHeight, bar + divider + SearchPanel.shortcutsHeight)

        let (_, empty) = make(accounts: [])
        XCTAssertEqual(empty.preferredHeight, bar + divider + SearchPanel.stateHeight)
    }

    func testActionMenuMakesRoomForItself() {
        let (_, model) = make(accounts: [open], rows: [Self.row("1")])
        model.query = "item"
        model.showActions()
        let menu = CGFloat(model.actions.count) * SearchPanel.menuRowHeight + SearchPanel.listPadding * 2
        XCTAssertGreaterThanOrEqual(model.preferredHeight, bar + divider + menu)
    }
}
