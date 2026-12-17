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

    // MARK: Touch ID first (Task 12 trial)

    func testTouchIDIsFirstMethodWithEntry() {
        XCTAssertEqual(makeModel(account: alice).method, .password, "No entry: the password field")

        touchID.entries = ["a1"]
        XCTAssertEqual(makeModel(account: alice).method, .touchID)
    }

    func testStartPromptsTouchIDOnce() async {
        touchID.entries = ["a1"]
        touchID.unlockOutcome = .cancelled
        let model = makeModel(account: alice)

        await model.start()
        await model.start()

        XCTAssertEqual(touchID.unlockCalls, ["a1"], "The window prompts one time by itself")
        XCTAssertEqual(model.method, .touchID, "A cancel keeps Touch ID as the method")
        XCTAssertNil(model.error)
    }

    func testStartUnlocksWithTouchID() async {
        touchID.entries = ["a1"]
        touchID.onUnlock = { [unowned self] id in vault.acceptedUserKeys[id] = []; try? vault.unlockUserKey(accountId: id, key: Data()) }
        let model = makeModel(account: alice)

        await model.start()

        XCTAssertEqual(unlocked, ["a1"])
    }

    func testStartWithoutEntryDoesNotPrompt() async {
        let model = makeModel(account: alice)

        await model.start()

        XCTAssertTrue(touchID.unlockCalls.isEmpty)
        XCTAssertEqual(model.method, .password)
    }

    func testUsePasswordAndBack() {
        touchID.entries = ["a1"]
        let model = makeModel(account: alice)

        model.usePassword()
        XCTAssertEqual(model.method, .password)

        model.useTouchID()
        XCTAssertEqual(model.method, .touchID)
    }

    func testUseTouchIDWithoutEntryKeepsPassword() {
        let model = makeModel(account: alice)

        model.useTouchID()

        XCTAssertEqual(model.method, .password)
    }

    func testPasswordRequiredSwitchesToPassword() async {
        touchID.entries = ["a1"]
        touchID.unlockOutcome = .passwordRequired
        let model = makeModel(account: alice)

        await model.start()

        XCTAssertEqual(model.method, .password)
        XCTAssertTrue(unlocked.isEmpty)
    }

    func testAccountChangeSetsMethod() {
        touchID.entries = ["a1"]
        let model = makeModel()
        XCTAssertEqual(model.method, .touchID)

        model.selectedAccountId = "a2"
        XCTAssertEqual(model.method, .password)

        model.selectedAccountId = "a1"
        XCTAssertEqual(model.method, .touchID)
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

    // MARK: Lock of another account (M-2)

    /// Waits for `condition` with a deadline (no hang when it never holds).
    private func waitFor(_ condition: () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(2)
        while !condition() {
            if Date() > end { return false }
            try? await Task.sleep(for: .milliseconds(5))
        }
        return true
    }

    /// The core refuses the unlock (`locked`) because another account locked during the
    /// KDF (the generation is shared). The window is open and the account is the same: the
    /// unlock runs once more and opens the account.
    func testUnlockRetriesOnceAfterLockOfAnotherAccount() async {
        let model = makeModel(account: alice)
        vault.holdUnlock = true
        vault.unlockPasswordError = .locked
        model.password = "test-password"

        let task = Task { await model.unlock() }
        let held = await waitFor { vault.isUnlockHeld }
        XCTAssertTrue(held)
        state.lock(accountId: "a2")
        vault.releaseUnlock()

        let retried = await waitFor { vault.unlockPasswordCalls.count == 2 && vault.isUnlockHeld }
        XCTAssertTrue(retried, "The unlock runs again")
        vault.unlockPasswordError = nil
        vault.holdUnlock = false
        vault.releaseUnlock()
        await task.value

        XCTAssertEqual(unlocked, ["a1"])
        XCTAssertNil(model.error)
        XCTAssertTrue(state.accounts.first { $0.id == "a1" }!.unlocked)
    }

    /// The retry also loses: the window shows the fixed message. No third try.
    func testUnlockShowsMessageWhenAnotherLockWinsTwice() async {
        let model = makeModel(account: alice)
        vault.holdUnlock = true
        vault.unlockPasswordError = .locked
        model.password = "test-password"

        let task = Task { await model.unlock() }
        _ = await waitFor { vault.isUnlockHeld }
        state.lock(accountId: "a2")
        vault.releaseUnlock()
        let retried = await waitFor { vault.unlockPasswordCalls.count == 2 && vault.isUnlockHeld }
        XCTAssertTrue(retried, "The unlock runs again")
        state.lock(accountId: "a2")
        vault.holdUnlock = false
        vault.releaseUnlock()
        await task.value

        XCTAssertEqual(vault.unlockPasswordCalls.count, 2)
        XCTAssertEqual(model.error, .lockedDuringUnlock)
        XCTAssertEqual(model.error?.message, String(localized: "The vault locked during unlock. Try again."))
        XCTAssertTrue(unlocked.isEmpty)
        XCTAssertFalse(state.anyUnlocked)
    }

    /// Plan 3 gap: only another account locked during the KDF and this account opened. The
    /// lock does not affect it, so it stays open and the success path runs.
    func testUnlockSucceedsWhenOnlyAnotherAccountLocked() async {
        let model = makeModel(account: alice)
        vault.holdUnlock = true
        model.password = "test-password"

        let task = Task { await model.unlock() }
        let held = await waitFor { vault.isUnlockHeld }
        XCTAssertTrue(held)
        state.lock(accountId: "a2")
        vault.releaseUnlock()
        await task.value

        XCTAssertEqual(unlocked, ["a1"])
        XCTAssertEqual(touchID.enrolled, ["a1"])
        XCTAssertNil(model.error)
        XCTAssertEqual(vault.unlockPasswordCalls.count, 1, "No retry for a success")
        XCTAssertTrue(state.accounts.first { $0.id == "a1" }!.unlocked, "The account stays open")
    }
}
