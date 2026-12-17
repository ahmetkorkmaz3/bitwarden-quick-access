import Foundation
import QuickVaultCore
import XCTest
@testable import QuickVault

/// The sync timer with a hand-moved clock and a fake vault: no network, no real wait.
@MainActor
final class SyncSchedulerTests: XCTestCase {
    private static let syncedAt = Date(timeIntervalSince1970: 1_800_000_000)

    private var vault: FakeVault!
    private var state: AppState!
    private var clock: ManualClock!
    private var scheduler: SyncScheduler!

    private func setUpScheduler(unlocked: Bool) {
        vault = FakeVault(accounts: [FakeVault.account("a1", email: "alice@example.test", unlocked: unlocked)])
        state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        clock = ManualClock()
        scheduler = SyncScheduler(appState: state, clock: clock, now: { Self.syncedAt })
        scheduler.start()
    }

    private func unlockA1() {
        vault.accountList[0].unlocked = true
        state.refreshAccounts()
    }

    // MARK: Brief tests

    func testSyncOnUnlock() async {
        setUpScheduler(unlocked: false)
        XCTAssertFalse(scheduler.isTimerScheduled, "No account open: no timer")

        unlockA1()
        await scheduler.waitUntilIdle()

        XCTAssertEqual(vault.syncedAccountIds, ["a1"])
        XCTAssertEqual(state.syncStatus, .synced(Self.syncedAt))
        XCTAssertTrue(scheduler.isTimerScheduled)
    }

    func testSyncEveryFiveMinutes() async {
        setUpScheduler(unlocked: true)
        XCTAssertTrue(scheduler.isTimerScheduled)

        clock.advance(by: .seconds(299))
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, [])

        clock.advance(by: .seconds(1))
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1"])

        clock.advance(by: SyncScheduler.interval)
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1", "a1"])

        // Locked: the timer stops.
        state.lockAll()
        XCTAssertFalse(scheduler.isTimerScheduled)
        XCTAssertEqual(clock.pendingCount, 0)
        clock.advance(by: SyncScheduler.interval)
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1", "a1"])
    }

    func testNoParallelSyncForSameAccount() async {
        setUpScheduler(unlocked: true)
        vault.holdSyncs = true

        scheduler.syncNow()
        while vault.heldSyncCount == 0 { await Task.yield() }
        scheduler.syncNow()
        scheduler.sync(accountId: "a1")
        clock.advance(by: SyncScheduler.interval)
        for _ in 0..<20 { await Task.yield() }

        XCTAssertEqual(vault.syncedAccountIds, ["a1"], "No second sync while one runs, and none queued")
        XCTAssertEqual(state.syncStatus, .syncing)

        vault.releaseSyncs()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1"])

        vault.holdSyncs = false
        scheduler.syncNow()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1", "a1"])
    }

    func testSyncFailureKeepsVaultOpen() async {
        setUpScheduler(unlocked: true)
        vault.syncError = .network

        scheduler.syncNow()
        await scheduler.waitUntilIdle()

        XCTAssertTrue(state.accounts[0].unlocked)
        XCTAssertTrue(vault.lockedAccountIds.isEmpty)
        XCTAssertEqual(state.syncStatus, .failed(.network))

        // SessionExpired: the vault stays open, the menu asks to sign in again.
        vault.syncError = .sessionExpired
        scheduler.syncNow()
        await scheduler.waitUntilIdle()
        XCTAssertTrue(state.accounts[0].unlocked)
        XCTAssertEqual(state.sessionExpiredAccounts, ["a1"])
        let menu = StatusItemController(appState: state).makeMenu()
        XCTAssertNotNil(menu.items.first { $0.identifier?.rawValue == "signInAgain.a1" })

        // KeyRotated: the vault stays open with a warning and "Remove and add again".
        vault.syncError = .keyRotated
        scheduler.syncNow()
        await scheduler.waitUntilIdle()
        XCTAssertTrue(state.accounts[0].unlocked)
        XCTAssertEqual(state.keyRotatedAccounts, ["a1"])
        let warned = StatusItemController(appState: state).makeMenu()
        XCTAssertNotNil(warned.items.first { $0.identifier?.rawValue == "removeAndAddAgain.a1" })

        // A good sync clears the flags.
        vault.syncError = nil
        scheduler.syncNow()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(state.syncStatus, .synced(Self.syncedAt))
        XCTAssertTrue(state.sessionExpiredAccounts.isEmpty)
        XCTAssertTrue(state.keyRotatedAccounts.isEmpty)
    }

    func testUnexpectedErrorLocksAccount() async {
        setUpScheduler(unlocked: true)
        vault.syncError = .other

        scheduler.syncNow()
        await scheduler.waitUntilIdle()

        XCTAssertEqual(vault.lockedAccountIds, ["a1"])
        XCTAssertFalse(state.accounts[0].unlocked)
        XCTAssertEqual(state.syncStatus, .failed(.other))
        XCTAssertFalse(scheduler.isTimerScheduled)
    }

    // MARK: R17

    func testChangedSyncReloadsSelectedDetail() async {
        setUpScheduler(unlocked: true)
        let ref = ItemRef(accountId: "a1", cipherId: "c1")
        func row(_ name: String) -> ItemRow {
            ItemRow(
                item: ref, accountLabel: "alice@example.test", kind: .login, name: name,
                subtitle: "user", firstHost: nil, favorite: false, reprompt: false, hasTotp: false, contextMatch: false)
        }
        func detail(_ name: String) -> ItemDetail {
            ItemDetail(
                row: row(name), uris: [],
                fields: [FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true)],
                viewPassword: true)
        }
        vault.rows = [row("Old")]
        vault.details[ref] = detail("Old")
        let model = SearchModel(appState: state)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        model.refresh()
        XCTAssertEqual(model.detail?.row.name, "Old")

        // A sync with no change keeps the loaded detail.
        vault.rows = [row("New")]
        vault.details[ref] = detail("New")
        scheduler.syncNow()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(model.detail?.row.name, "Old")

        // A sync that changed the vault reloads it, though the ItemRef is the same.
        vault.syncReport = SyncReport(changed: true, items: 1, skipped: 0, failedOrgs: 0)
        scheduler.syncNow()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(model.detail?.row.name, "New")
        XCTAssertEqual(model.rows.first?.name, "New")
    }

    func testMenuSyncNowUsesScheduler() async {
        setUpScheduler(unlocked: true)
        state.onSyncNow()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1"])
    }

    // MARK: Fix round 1

    func testLockedSyncIsSilent() async {
        setUpScheduler(unlocked: true)
        vault.syncError = .locked

        scheduler.syncNow()
        await scheduler.waitUntilIdle()

        XCTAssertEqual(state.syncStatus, .idle, "No \"Sync failed\"")
        XCTAssertNil(state.lastError)
        let menu = StatusItemController(appState: state).makeMenu()
        XCTAssertNil(menu.items.first { $0.identifier?.rawValue == "syncFailed" })
    }

    func testLockDuringSyncLeavesNoValues() async {
        setUpScheduler(unlocked: true)
        let ref = ItemRef(accountId: "a1", cipherId: "c1")
        let row = ItemRow(
            item: ref, accountLabel: "alice@example.test", kind: .login, name: "Example",
            subtitle: "user", firstHost: nil, favorite: false, reprompt: false, hasTotp: false, contextMatch: false)
        vault.rows = [row]
        vault.details[ref] = ItemDetail(
            row: row, uris: [],
            fields: [
                FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
            ],
            viewPassword: true)
        vault.fieldValues[ref] = [.username: "user", .password: "test-secret"]
        let model = SearchModel(appState: state)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        model.refresh()
        model.revealed[.password] = "test-secret"
        let monitor = LockMonitor(
            appState: state, searchModel: model, clock: clock,
            workspaceCenter: NotificationCenter(), distributedCenter: NotificationCenter())
        monitor.start()
        defer { monitor.stop() }

        // A sync with changes runs while the lock event comes.
        vault.holdSyncs = true
        vault.syncReport = SyncReport(changed: true, items: 1, skipped: 0, failedOrgs: 0)
        scheduler.syncNow()
        while vault.heldSyncCount == 0 { await Task.yield() }
        monitor.lockAll()
        vault.releaseSyncs()
        await scheduler.waitUntilIdle()

        XCTAssertFalse(state.anyUnlocked)
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertTrue(model.plainValues.isEmpty)
        XCTAssertNil(model.detail)
        XCTAssertEqual(model.state, .allLocked(state.accounts))
        XCTAssertFalse(scheduler.isTimerScheduled)

        // The same with a sync that the core ends with `locked`.
        vault.holdSyncs = false
        vault.syncReport = SyncReport(changed: false, items: 0, skipped: 0, failedOrgs: 0)
        vault.accountList[0].unlocked = true
        state.refreshAccounts()
        await scheduler.waitUntilIdle()
        vault.holdSyncs = true
        vault.syncError = .locked
        scheduler.syncNow()
        while vault.heldSyncCount == 0 { await Task.yield() }
        monitor.lockAll()
        vault.releaseSyncs()
        await scheduler.waitUntilIdle()
        XCTAssertFalse(state.anyUnlocked)
        XCTAssertNil(model.detail)
        if case .failed = state.syncStatus { XCTFail("A lock during a sync is not a sync failure") }
    }

    func testNewAccountSyncsOnlyOnce() async {
        setUpScheduler(unlocked: false)
        // `finish` adds a new account, unlocked and synced by the core.
        vault.accountList.append(FakeVault.account("new", email: "new@example.test", unlocked: true))
        state.refreshAccounts()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, [], "The core's first sync is enough")
        XCTAssertTrue(scheduler.isTimerScheduled)

        // A later unlock of a known account syncs it.
        unlockA1()
        await scheduler.waitUntilIdle()
        XCTAssertEqual(vault.syncedAccountIds, ["a1"])
    }

    func testResumeSyncsOnlyThatAccount() async {
        setUpScheduler(unlocked: true)
        vault.accountList.append(FakeVault.account("a2", email: "bob@example.test", unlocked: true))
        state.refreshAccounts()
        await scheduler.waitUntilIdle()
        let before = vault.syncedAccountIds.count

        state.onSyncAccount("a2")
        await scheduler.waitUntilIdle()

        XCTAssertEqual(Array(vault.syncedAccountIds.dropFirst(before)), ["a2"])
    }

    // MARK: Task 11 fix round 1

    func testSyncErrorOfRemovedAccountIsDropped() async throws {
        setUpScheduler(unlocked: true)
        vault.holdSyncs = true
        vault.syncError = .sessionExpired
        scheduler.sync(accountId: "a1")
        while vault.heldSyncCount == 0 { await Task.yield() }

        try vault.removeAccount(accountId: "a1")
        vault.releaseSyncs()
        await scheduler.waitUntilIdle()

        XCTAssertNotEqual(state.syncStatus, .failed(.sessionExpired), "No \"Sync failed\" for a removed account")
        XCTAssertNil(state.lastError)
        XCTAssertFalse(state.sessionExpiredAccounts.contains("a1"))
        XCTAssertFalse(state.isAccountBusy("a1"))
    }
}
