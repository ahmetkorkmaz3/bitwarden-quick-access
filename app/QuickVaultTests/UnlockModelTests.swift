import Foundation
import QuickVaultCore
import XCTest
@testable import QuickVault

/// A Touch ID stand-in: records the calls, prompts nothing.
@MainActor
final class FakeTouchID: TouchIDUnlocking {
    var entries: Set<String> = []
    var unlockOutcome: BiometricUnlock.Outcome = .unlocked
    /// Run on a successful `unlock` (the fake vault opens the account).
    var onUnlock: (String) -> Void = { _ in }
    private(set) var enrolled: [String] = []
    private(set) var removed: [String] = []
    private(set) var unlockCalls: [String] = []

    func hasEntry(account: String) -> Bool { entries.contains(account) }

    @discardableResult
    func enroll(account: String) -> Bool {
        enrolled.append(account)
        entries.insert(account)
        return true
    }

    /// Runs during the prompt (before `stillValid` is checked).
    var duringPrompt: () -> Void = {}

    func unlock(account: String, stillValid: @escaping @MainActor () -> Bool) async -> BiometricUnlock.Outcome {
        unlockCalls.append(account)
        duringPrompt()
        guard stillValid() else { return .cancelled }
        if unlockOutcome == .unlocked { onUnlock(account) }
        return unlockOutcome
    }

    func remove(account: String) {
        removed.append(account)
        entries.remove(account)
    }
}

@MainActor
final class UnlockModelTests: XCTestCase {
    private let alice = FakeVault.account("a1", email: "alice@example.test", unlocked: false)
    private let bob = FakeVault.account("a2", email: "bob@example.test", unlocked: false)

    private var vault: FakeVault!
    private var state: AppState!
    private var touchID: FakeTouchID!
    private var unlocked: [String] = []
    private var reloginRequests: [String] = []
    private var removeRequests: [String] = []

    override func setUp() async throws {
        vault = FakeVault(accounts: [alice, bob])
        vault.unlockPasswords = ["a1": "test-password", "a2": "other-password"]
        var settings = Settings()
        settings.touchIDEnabled = true
        state = AppState(vault: vault, settings: settings)
        state.refreshAccounts()
        touchID = FakeTouchID()
        unlocked = []
        reloginRequests = []
        removeRequests = []
    }

    private func makeModel(account: AccountView? = nil) -> UnlockModel {
        let model = UnlockModel(appState: state, touchID: touchID, account: account)
        model.onUnlocked = { [unowned self] in unlocked.append($0) }
        model.onSessionExpired = { [unowned self] in reloginRequests.append($0.id) }
        model.onRemoveAndAddAgain = { [unowned self] in removeRequests.append($0.id) }
        return model
    }

    // MARK: Brief tests

    func testWrongPasswordShowsError() async {
        let model = makeModel(account: alice)
        model.password = "wrong-password"

        await model.unlock()

        XCTAssertEqual(model.error, .invalidCredentials)
        XCTAssertEqual(model.password, "", "The typed password is not kept")
        XCTAssertTrue(unlocked.isEmpty)
        XCTAssertTrue(touchID.enrolled.isEmpty)
        XCTAssertFalse(model.isBusy)
        XCTAssertFalse(state.accounts.first { $0.id == "a1" }!.unlocked)
    }

    func testUnlockEnrollsTouchIDWhenEnabled() async {
        let model = makeModel(account: alice)
        model.password = "test-password"

        await model.unlock()

        XCTAssertNil(model.error)
        XCTAssertEqual(unlocked, ["a1"])
        XCTAssertEqual(touchID.enrolled, ["a1"])
        XCTAssertTrue(state.accounts.first { $0.id == "a1" }!.unlocked, "The state reads the accounts again")
        XCTAssertEqual(model.password, "")

        // Touch ID off: no enrollment.
        state.settings.touchIDEnabled = false
        let other = makeModel(account: bob)
        other.password = "other-password"
        await other.unlock()
        XCTAssertEqual(unlocked, ["a1", "a2"])
        XCTAssertEqual(touchID.enrolled, ["a1"])
    }

    func testSessionExpiredOpensRelogin() async {
        vault.unlockPasswordError = .sessionExpired
        let model = makeModel(account: alice)
        model.password = "test-password"

        await model.unlock()

        XCTAssertEqual(reloginRequests, ["a1"])
        XCTAssertEqual(model.password, "")
        XCTAssertTrue(unlocked.isEmpty)
    }

    func testKeyRotatedOffersRemove() async {
        vault.unlockPasswordError = .keyRotated
        let model = makeModel(account: alice)
        XCTAssertFalse(model.offersRemove)
        model.password = "test-password"

        await model.unlock()

        XCTAssertEqual(model.error, .keyRotated)
        XCTAssertTrue(model.offersRemove)
        model.removeAndAddAgain()
        XCTAssertEqual(removeRequests, ["a1"])
    }

    // MARK: More

    func testNoAccountGivenListsLockedAccounts() {
        vault.accountList[1].unlocked = true
        state.refreshAccounts()

        let model = makeModel()

        XCTAssertEqual(model.accounts.map(\.id), ["a1"], "Only the locked accounts")
        XCTAssertEqual(model.selectedAccountId, "a1")
    }

    func testTouchIDOfferedOnlyWithEntry() async {
        let model = makeModel(account: alice)
        XCTAssertFalse(model.canUseTouchID)

        touchID.entries = ["a1"]
        touchID.onUnlock = { [unowned self] id in vault.acceptedUserKeys[id] = []; try? vault.unlockUserKey(accountId: id, key: Data()) }
        let withEntry = makeModel(account: alice)
        XCTAssertTrue(withEntry.canUseTouchID)

        await withEntry.unlockWithTouchID()

        XCTAssertEqual(touchID.unlockCalls, ["a1"])
        XCTAssertEqual(unlocked, ["a1"])
        XCTAssertTrue(touchID.enrolled.isEmpty, "A Touch ID unlock does not enroll again")
    }

    func testTouchIDCancelShowsNothing() async {
        touchID.entries = ["a1"]
        touchID.unlockOutcome = .cancelled
        let model = makeModel(account: alice)

        await model.unlockWithTouchID()

        XCTAssertNil(model.error)
        XCTAssertTrue(unlocked.isEmpty)
    }

    // MARK: Fix round 1 (R19)

    func testLockDuringUnlockDoesNotEnrollOrShowPanel() async {
        let model = makeModel(account: alice)
        vault.holdUnlock = true
        model.password = "test-password"

        let task = Task { await model.unlock() }
        while !vault.isUnlockHeld { await Task.yield() }
        state.lockAll()
        // The fake vault opens anyway (as a core without the R19 check would).
        vault.releaseUnlock()
        await task.value

        XCTAssertTrue(unlocked.isEmpty, "No onUnlocked: the panel does not show")
        XCTAssertTrue(touchID.enrolled.isEmpty, "No Touch ID enrollment")
        XCTAssertFalse(state.anyUnlocked, "The account is locked again")
        XCTAssertFalse(vault.accountList.contains(where: \.unlocked))
        XCTAssertNil(model.error)
    }

    func testLockDuringUnlockWithLockedResultIsSilent() async {
        let model = makeModel(account: alice)
        vault.holdUnlock = true
        vault.unlockPasswordError = .locked
        model.password = "test-password"

        let task = Task { await model.unlock() }
        while !vault.isUnlockHeld { await Task.yield() }
        state.lockAll()
        vault.releaseUnlock()
        await task.value

        XCTAssertNil(model.error)
        XCTAssertTrue(unlocked.isEmpty)
        XCTAssertFalse(state.anyUnlocked)
    }

    func testClosedWindowUnlockDoesNotContinue() async {
        let model = makeModel(account: alice)
        vault.holdUnlock = true
        model.password = "test-password"

        let task = Task { await model.unlock() }
        while !vault.isUnlockHeld { await Task.yield() }
        model.close()
        vault.releaseUnlock()
        await task.value

        XCTAssertTrue(unlocked.isEmpty)
        XCTAssertTrue(touchID.enrolled.isEmpty)
        XCTAssertFalse(state.anyUnlocked, "A closed window leaves the account locked")
    }

    func testLockDuringTouchIDPromptKeepsLocked() async {
        touchID.entries = ["a1"]
        touchID.onUnlock = { [unowned self] id in
            vault.acceptedUserKeys[id] = []
            try? vault.unlockUserKey(accountId: id, key: Data())
        }
        touchID.duringPrompt = { [unowned self] in state.lockAll() }
        let model = makeModel(account: alice)

        await model.unlockWithTouchID()

        XCTAssertTrue(unlocked.isEmpty)
        XCTAssertFalse(state.anyUnlocked)
        XCTAssertTrue(vault.unlockUserKeyCalls.isEmpty, "The key does not open the vault")
    }
}
