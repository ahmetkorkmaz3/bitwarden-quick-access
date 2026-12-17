import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

final class StatusMenuTests: XCTestCase {
    @MainActor
    private func makeController(
        _ vault: FakeVault, updater: (any AppUpdating)? = nil
    ) -> (AppState, StatusItemController) {
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        return (state, StatusItemController(appState: state, updater: updater))
    }

    @MainActor
    private func item(_ menu: NSMenu, _ id: String) -> NSMenuItem? {
        menu.items.first { $0.identifier?.rawValue == id }
    }

    @MainActor
    func testMenuListsAccountsWithLockState() throws {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
            FakeVault.account("a2", email: "bob@example.com", server: "vault.example.org", unlocked: false),
        ])
        let (_, controller) = makeController(vault)

        let menu = controller.makeMenu()
        let rows = menu.items.filter { $0.representedObject is String }
        XCTAssertEqual(rows.count, 2)

        let alice = try XCTUnwrap(item(menu, "account.a1"))
        XCTAssertTrue(alice.title.contains("alice@example.com"))
        XCTAssertTrue(alice.title.contains("bitwarden.com"))
        XCTAssertEqual(alice.image?.accessibilityDescription, String(localized: "Unlocked"))
        XCTAssertEqual(alice.accessibilityLabel(), "alice@example.com, bitwarden.com, \(String(localized: "Unlocked"))")

        let bob = try XCTUnwrap(item(menu, "account.a2"))
        XCTAssertTrue(bob.title.contains("bob@example.com"))
        XCTAssertTrue(bob.title.contains("vault.example.org"))
        XCTAssertEqual(bob.image?.accessibilityDescription, String(localized: "Locked"))
        XCTAssertEqual(bob.accessibilityLabel(), "bob@example.com, vault.example.org, \(String(localized: "Locked"))")

        // Plan 6: the rows show a colored dot (green open, orange locked), 8 pt.
        XCTAssertEqual(alice.image?.size, NSSize(width: 8, height: 8))
        XCTAssertFalse(alice.image?.isTemplate ?? true)

        // Plan 6: the fixed items, in the order of the design (spec 7.6).
        let fixed = menu.items.compactMap { $0.identifier?.rawValue }.filter { !$0.hasPrefix("account.") }
        XCTAssertEqual(fixed, [
            "openPanel", "accountsHeader", "addAccount", "syncNow", "lockAll", "settings",
            "checkForUpdates", "quit",
        ])
        XCTAssertEqual(item(menu, "openPanel")?.title, String(localized: "Search Vault"))
        XCTAssertEqual(item(menu, "quit")?.title, String(localized: "Quit QuickVault"))
        XCTAssertFalse(item(menu, "accountsHeader")?.isEnabled ?? true)
        for menuItem in menu.items where !menuItem.isSeparatorItem {
            XCTAssertFalse(menuItem.accessibilityLabel()?.isEmpty ?? true, "no label: \(menuItem.title)")
        }
    }

    @MainActor
    func testCheckForUpdatesItemCallsUpdater() throws {
        let updater = FakeUpdater()
        let (_, controller) = makeController(FakeVault(), updater: updater)
        let menu = controller.makeMenu()
        let check = try XCTUnwrap(item(menu, "checkForUpdates"))
        let settings = try XCTUnwrap(item(menu, "settings"))
        // Plan 6: "Check for Updates…" follows "Settings…" (spec 7.6).
        XCTAssertGreaterThan(menu.index(of: check), menu.index(of: settings))
        XCTAssertEqual(check.title, String(localized: "Check for Updates…"))
        XCTAssertFalse(check.accessibilityLabel()?.isEmpty ?? true)
        XCTAssertTrue(check.isEnabled)

        menu.performActionForItem(at: menu.index(of: check))
        XCTAssertEqual(updater.checkCount, 1)

        updater.canCheckForUpdates = false
        let busy = try XCTUnwrap(item(controller.makeMenu(), "checkForUpdates"))
        XCTAssertFalse(busy.isEnabled)
    }

    @MainActor
    func testCheckForUpdatesItemIsOffWithoutUpdater() throws {
        let (_, controller) = makeController(FakeVault())
        let check = try XCTUnwrap(item(controller.makeMenu(), "checkForUpdates"))
        XCTAssertFalse(check.isEnabled)
    }

    @MainActor
    func testNoAccountsShowsPlaceholderRow() throws {
        let (_, controller) = makeController(FakeVault())
        let menu = controller.makeMenu()
        let row = try XCTUnwrap(item(menu, "noAccounts"))
        XCTAssertFalse(row.isEnabled)
    }

    @MainActor
    func testLockAllCallsVault() throws {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
        ])
        let (state, controller) = makeController(vault)
        XCTAssertEqual(controller.iconName, "StatusIcon")

        let menu = controller.makeMenu()
        let lockAll = try XCTUnwrap(item(menu, "lockAll"))
        XCTAssertTrue(lockAll.isEnabled)
        menu.performActionForItem(at: menu.index(of: lockAll))

        XCTAssertEqual(vault.lockAllCalls, 1)
        XCTAssertEqual(state.accounts.map(\.unlocked), [false])
        XCTAssertEqual(controller.iconName, "StatusIconLocked")
    }

    @MainActor
    // Plan 6: the status item shows the QuickVault glyph, not a lock symbol.
    func testIconShowsUnlockedWhenAnyAccountOpen() {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: false),
            FakeVault.account("a2", email: "bob@example.com", unlocked: false),
        ])
        let (state, controller) = makeController(vault)
        XCTAssertEqual(controller.iconName, "StatusIconLocked")

        vault.accountList[1].unlocked = true
        state.refreshAccounts()
        XCTAssertEqual(controller.iconName, "StatusIcon")

        vault.accountList[1].unlocked = false
        state.refreshAccounts()
        XCTAssertEqual(controller.iconName, "StatusIconLocked")
    }

    @MainActor
    func testSyncNowSyncsEveryUnlockedAccount() async {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
            FakeVault.account("a2", email: "bob@example.com", unlocked: false),
            FakeVault.account("a3", email: "carol@example.com", unlocked: true),
        ])
        let (state, _) = makeController(vault)

        await state.syncNow()

        XCTAssertEqual(vault.syncedAccountIds, ["a1", "a3"])
        guard case .synced = state.syncStatus else {
            return XCTFail("status: \(state.syncStatus)")
        }
        XCTAssertNil(state.lastError)
    }

    @MainActor
    func testSyncFailureIsReported() async {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
        ])
        vault.syncError = .network
        let (state, _) = makeController(vault)

        await state.syncNow()

        XCTAssertEqual(state.syncStatus, .failed(.network))
        XCTAssertEqual(state.lastError, .network)
    }

    @MainActor
    func testMenuActionsCallAppStateHooks() throws {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: false),
        ])
        let (state, controller) = makeController(vault)
        var calls: [String] = []
        state.onOpenPanel = { calls.append("open") }
        state.onAddAccount = { calls.append("add") }
        state.onOpenSettings = { calls.append("settings") }
        state.onUnlockRequested = { calls.append("unlock \($0?.id ?? "any")") }

        let menu = controller.makeMenu()
        for id in ["openPanel", "addAccount", "settings", "account.a1"] {
            let menuItem = try XCTUnwrap(item(menu, id))
            menu.performActionForItem(at: menu.index(of: menuItem))
        }
        XCTAssertEqual(calls, ["open", "add", "settings", "unlock a1"])
    }

    @MainActor
    func testFailedSyncShowsErrorRow() async throws {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
        ])
        vault.syncError = .network
        let (state, controller) = makeController(vault)
        XCTAssertNil(item(controller.makeMenu(), "syncFailed"))

        await state.syncNow()

        let row = try XCTUnwrap(item(controller.makeMenu(), "syncFailed"))
        XCTAssertFalse(row.isEnabled)
        XCTAssertTrue(row.title.contains(UserFacingError.network.message))
        XCTAssertEqual(row.accessibilityLabel(), row.title)
    }

    @MainActor
    func testSuccessfulSyncClearsErrorRow() async {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
        ])
        vault.syncError = .server(status: 500)
        let (state, controller) = makeController(vault)
        await state.syncNow()
        XCTAssertNotNil(item(controller.makeMenu(), "syncFailed"))

        vault.syncError = nil
        await state.syncNow()

        XCTAssertNil(item(controller.makeMenu(), "syncFailed"))
    }

    @MainActor
    func testOpenItemShowsShortcut() throws {
        let (_, controller) = makeController(FakeVault())
        let open = try XCTUnwrap(item(controller.makeMenu(), "openPanel"))
        XCTAssertEqual(open.keyEquivalent, " ")
        XCTAssertEqual(open.keyEquivalentModifierMask, [.command, .shift])
    }

    @MainActor
    func testClickOnUnlockedRowLocksAccount() throws {
        let vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "alice@example.com", unlocked: true),
        ])
        let (state, controller) = makeController(vault)
        var unlockRequests = 0
        state.onUnlockRequested = { _ in unlockRequests += 1 }

        let menu = controller.makeMenu()
        let row = try XCTUnwrap(item(menu, "account.a1"))
        XCTAssertTrue(row.isEnabled)
        menu.performActionForItem(at: menu.index(of: row))

        XCTAssertEqual(vault.lockedAccountIds, ["a1"])
        XCTAssertEqual(state.accounts.map(\.unlocked), [false])
        XCTAssertEqual(unlockRequests, 0)
        XCTAssertEqual(controller.iconName, "StatusIconLocked")
    }
}
