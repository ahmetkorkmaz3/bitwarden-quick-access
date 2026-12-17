import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

/// The lock events with private notification centers and a hand-moved clock: no real sleep,
/// screen lock or timer.
@MainActor
final class LockMonitorTests: XCTestCase {
    private let alice = FakeVault.account("a1", email: "alice@example.test", unlocked: true)
    private let bob = FakeVault.account("a2", email: "bob@example.test", unlocked: true)

    private var vault: FakeVault!
    private var state: AppState!
    private var model: SearchModel!
    private var clock: ManualClock!
    private var workspace: NotificationCenter!
    private var distributed: NotificationCenter!
    private var monitor: LockMonitor!
    private var lockEvents = 0
    private var loggedOut: [String] = []

    override func setUp() async throws {
        vault = FakeVault(accounts: [alice, bob])
        state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        model = SearchModel(appState: state)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        clock = ManualClock()
        workspace = NotificationCenter()
        distributed = NotificationCenter()
        lockEvents = 0
        loggedOut = []
        monitor = LockMonitor(
            appState: state, searchModel: model, clock: clock,
            workspaceCenter: workspace, distributedCenter: distributed)
        monitor.onLock = { [unowned self] in lockEvents += 1 }
        monitor.onLoggedOut = { [unowned self] in loggedOut.append($0) }
        monitor.start()
    }

    override func tearDown() async throws {
        monitor.stop()
    }

    private var anyUnlocked: Bool { state.accounts.contains(where: \.unlocked) }

    // MARK: Brief tests

    func testSleepLocksAll() {
        workspace.post(name: NSWorkspace.willSleepNotification, object: nil)

        XCTAssertEqual(vault.lockAllCalls, 1)
        XCTAssertFalse(anyUnlocked)
        XCTAssertEqual(lockEvents, 1, "The panel hides and the own windows close")
    }

    func testScreenLockLocksAll() {
        distributed.post(name: LockMonitor.screenIsLocked, object: nil)

        XCTAssertEqual(vault.lockAllCalls, 1)
        XCTAssertFalse(anyUnlocked)
        XCTAssertEqual(lockEvents, 1)
    }

    func testSessionResignLocksAll() {
        workspace.post(name: NSWorkspace.sessionDidResignActiveNotification, object: nil)

        XCTAssertEqual(vault.lockAllCalls, 1)
        XCTAssertFalse(anyUnlocked)
        XCTAssertEqual(lockEvents, 1)
    }

    func testTickLocksExpired() {
        XCTAssertTrue(monitor.isTickScheduled, "Accounts are open: the tick timer runs")
        vault.timeouts = [TimedOut(accountId: "a1", logOut: false)]

        clock.advance(by: .seconds(29))
        XCTAssertEqual(vault.tickCalls, 0)
        clock.advance(by: .seconds(1))

        XCTAssertEqual(vault.tickCalls, 1)
        XCTAssertFalse(state.accounts.first { $0.id == "a1" }!.unlocked)
        XCTAssertTrue(state.accounts.first { $0.id == "a2" }!.unlocked)
        XCTAssertTrue(loggedOut.isEmpty)
        XCTAssertTrue(monitor.isTickScheduled, "a2 is still open")

        clock.advance(by: .seconds(30))
        XCTAssertEqual(vault.tickCalls, 2)

        // Every account locked: the timer stops (idle CPU about 0%).
        vault.timeouts = [TimedOut(accountId: "a2", logOut: false)]
        clock.advance(by: .seconds(30))
        XCTAssertEqual(vault.tickCalls, 3)
        XCTAssertFalse(monitor.isTickScheduled)
        XCTAssertEqual(clock.pendingCount, 0)

        // An unlock starts it again.
        vault.accountList[0].unlocked = true
        state.refreshAccounts()
        XCTAssertTrue(monitor.isTickScheduled)
    }

    func testLockClearsRevealedValues() {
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
        model.refresh()
        // Plan 6: values load only in the open detail.
        model.openDetail()
        model.revealed[.password] = "test-secret"
        XCTAssertNotNil(model.detail)
        XCTAssertFalse(model.plainValues.isEmpty)

        monitor.lockAll()

        XCTAssertTrue(model.revealed.isEmpty, "The shown password is gone")
        XCTAssertTrue(model.plainValues.isEmpty)
        XCTAssertNil(model.detail)
        XCTAssertEqual(model.state, .allLocked(state.accounts))
        XCTAssertEqual(lockEvents, 1)
    }

    /// I-2 (R3): a policy log-out locks the account and forgets its Touch ID entry. The
    /// menu does not offer "Sign in again" for the locked account: the first sync after the
    /// next unlock gives `sessionExpired`, and that marks it.
    func testPolicyLogOutDoesNotMarkSignInAgainWhileLocked() {
        vault.timeouts = [TimedOut(accountId: "a1", logOut: true)]

        clock.advance(by: LockMonitor.tickInterval)

        XCTAssertEqual(loggedOut, ["a1"], "The Touch ID entry goes")
        XCTAssertFalse(state.accounts.first { $0.id == "a1" }!.unlocked)
        XCTAssertTrue(state.sessionExpiredAccounts.isEmpty, "No \"Sign in again\" while the account is locked")
    }

    // MARK: More

    func testMenuLockAllUsesMonitor() {
        state.onLockAll()
        XCTAssertEqual(vault.lockAllCalls, 1)
        XCTAssertEqual(lockEvents, 1)
    }

    func testStopRemovesObservers() {
        monitor.stop()
        workspace.post(name: NSWorkspace.willSleepNotification, object: nil)
        XCTAssertEqual(vault.lockAllCalls, 0)
        XCTAssertEqual(clock.pendingCount, 0)
    }
}
