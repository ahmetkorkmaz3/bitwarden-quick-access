import Carbon.HIToolbox
import Foundation
import XCTest
@testable import QuickVault

/// A login item that records the calls. No real `SMAppService` registration.
@MainActor
final class FakeLoginItem: LoginItemService {
    var isEnabled = false
    var requiresApproval = false
    var registerError: (any Error)?
    private(set) var registerCalls = 0
    private(set) var unregisterCalls = 0

    func register() throws {
        registerCalls += 1
        if let registerError { throw registerError }
        isEnabled = true
    }

    func unregister() throws {
        unregisterCalls += 1
        isEnabled = false
    }
}

/// Touch ID entries in memory. No Secure Enclave, no Touch ID prompt.
@MainActor
final class FakeTouchIDEntries: TouchIDEntries {
    private(set) var removedAccounts: [String] = []
    private(set) var removeAllCalls = 0

    func remove(account: String) { removedAccounts.append(account) }
    func removeAll() { removeAllCalls += 1 }
}

private struct LoginItemFailure: LocalizedError {
    var errorDescription: String? { "Operation not permitted" }
}

@MainActor
final class SettingsModelTests: XCTestCase {
    private var vault: FakeVault!
    private var state: AppState!
    private var touchID: FakeTouchIDEntries!
    private var loginItem: FakeLoginItem!
    private var saved: [Settings] = []
    private var confirmations: [(account: String, message: String)] = []
    private var confirmAnswer = false
    private var biometryAvailable = true

    /// Combos no app uses (the hotkey tests use F18 and F19).
    private let rareCombo = KeyCombo(keyCode: UInt32(kVK_F17), modifiers: [.control, .option, .shift, .command])
    private let otherRareCombo = KeyCombo(keyCode: UInt32(kVK_F16), modifiers: [.control, .option, .shift, .command])

    override func setUp() async throws {
        vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "one@example.test", unlocked: true),
            FakeVault.account("a2", email: "two@example.test", server: "bitwarden.eu", unlocked: true),
            FakeVault.account("a3", email: "three@example.test", unlocked: false),
        ])
        state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        touchID = FakeTouchIDEntries()
        loginItem = FakeLoginItem()
        saved = []
        confirmations = []
        confirmAnswer = false
        biometryAvailable = true
    }

    private func makeModel() -> SettingsModel {
        SettingsModel(
            appState: state, touchID: touchID, loginItem: loginItem,
            biometryAvailable: { [unowned self] in biometryAvailable },
            save: { [unowned self] in saved.append($0) },
            confirmRemove: { [unowned self] account, message in
                confirmations.append((account.id, message))
                return confirmAnswer
            })
    }

    // MARK: Brief tests

    func testTimeoutChangeCallsVault() {
        let model = makeModel()
        model.setLockTimeout(minutes: 5)

        XCTAssertEqual(vault.timeoutMinutes, 5)
        XCTAssertEqual(state.settings.lockTimeoutMinutes, 5)
        XCTAssertEqual(saved.last?.lockTimeoutMinutes, 5)

        // Only the listed choices: no "Never", nothing else.
        model.setLockTimeout(minutes: 7)
        model.setLockTimeout(minutes: 0)
        XCTAssertEqual(vault.timeoutMinutes, 5)
        XCTAssertEqual(state.settings.lockTimeoutMinutes, 5)
        XCTAssertEqual(saved.count, 1)
        XCTAssertEqual(SettingsModel.lockTimeoutOptions, [1, 5, 15, 30, 60, 240])
    }

    func testPolicyLimitIsShown() {
        vault.policyLimits = ["a1": 20, "a2": 10, "a3": 2]
        let model = makeModel()
        model.setLockTimeout(minutes: 30)

        // a3 is locked: its policy is not known to the app, so the smallest is a2's.
        XCTAssertEqual(model.policyLimitMinutes, 10)
        XCTAssertEqual(
            model.policyLimitMessage, String(localized: "Your organization limits this to \(10) minutes"))

        model.setLockTimeout(minutes: 5)
        XCTAssertNil(model.policyLimitMinutes, "The selection is shorter than every policy")
        XCTAssertNil(model.policyLimitMessage)

        vault.policyLimits = [:]
        model.setLockTimeout(minutes: 240)
        XCTAssertNil(model.policyLimitMinutes)
    }

    func testRemoveNeedsConfirmation() {
        let model = makeModel()
        model.selectedAccountId = "a2"

        confirmAnswer = false
        model.removeSelected()
        XCTAssertEqual(confirmations.map(\.account), ["a2"])
        XCTAssertEqual(
            confirmations.first?.message,
            String(localized: "This removes the account from this Mac. The vault on the server does not change."))
        XCTAssertTrue(vault.removedAccountIds.isEmpty, "No removal without the confirmation")
        XCTAssertTrue(touchID.removedAccounts.isEmpty)
        XCTAssertEqual(state.accounts.count, 3)

        confirmAnswer = true
        model.removeSelected()
        XCTAssertEqual(vault.removedAccountIds, ["a2"])
        XCTAssertTrue(touchID.removedAccounts.contains("a2"))
        XCTAssertEqual(state.accounts.map(\.id), ["a1", "a3"], "The account list is read again")
        XCTAssertNotEqual(model.selectedAccountId, "a2")
    }

    func testTouchIDToggleOffClearsEntries() {
        let model = makeModel()
        model.setTouchIDEnabled(true)
        XCTAssertTrue(state.settings.touchIDEnabled)
        XCTAssertEqual(touchID.removeAllCalls, 0)

        model.setTouchIDEnabled(false)
        XCTAssertFalse(state.settings.touchIDEnabled)
        XCTAssertEqual(touchID.removeAllCalls, 1, "Off removes every entry at once")
        XCTAssertEqual(saved.last?.touchIDEnabled, false)
    }

    func testHotkeyChangeFailureRestoresOld() throws {
        let taken = try HotKey(combo: otherRareCombo) {}
        defer { withExtendedLifetime(taken) {} }
        state.settings.hotkey = rareCombo
        XCTAssertTrue(state.registerHotkey())
        let model = makeModel()

        model.hotkeyRecordingChanged(true)
        XCTAssertEqual(state.hotkeyStatus, .notRegistered, "Recording releases the live shortcut")
        model.hotkeyRecordingChanged(false)
        XCTAssertThrowsError(try model.changeHotkey(to: otherRareCombo)) { error in
            XCTAssertEqual(error as? HotKeyError, .registrationFailed(OSStatus(eventHotKeyExistsErr)))
        }

        XCTAssertEqual(state.settings.hotkey, rareCombo)
        XCTAssertEqual(state.hotkeyStatus, .registered)
        XCTAssertThrowsError(try HotKey(combo: rareCombo) {}, "The old combo is registered again")
        XCTAssertFalse(saved.contains { $0.hotkey == otherRareCombo }, "A failed combo is not saved")
        state.unregisterHotkey()
    }

    // MARK: More

    func testHotkeyChangeSavesNewCombo() throws {
        state.settings.hotkey = rareCombo
        XCTAssertTrue(state.registerHotkey())
        let model = makeModel()

        model.hotkeyRecordingChanged(true)
        model.hotkeyRecordingChanged(false)
        try model.changeHotkey(to: otherRareCombo)

        XCTAssertEqual(state.settings.hotkey, otherRareCombo)
        XCTAssertEqual(saved.last?.hotkey, otherRareCombo)
        XCTAssertNoThrow(try HotKey(combo: rareCombo) {}, "The old combo is free")
        state.unregisterHotkey()
    }

    func testRecordingCancelRegistersShortcutAgain() throws {
        state.settings.hotkey = rareCombo
        XCTAssertTrue(state.registerHotkey())
        let model = makeModel()

        model.hotkeyRecordingChanged(true)
        XCTAssertNoThrow(try HotKey(combo: rareCombo) {}, "Free while recording")
        model.hotkeyRecordingChanged(false)
        XCTAssertEqual(state.hotkeyStatus, .registered)
        XCTAssertThrowsError(try HotKey(combo: rareCombo) {}, "Registered again after the recording")
        state.unregisterHotkey()
    }

    func testTouchIDWithoutBiometryStaysOff() {
        biometryAvailable = false
        let model = makeModel()
        XCTAssertFalse(model.isTouchIDAvailable)
        XCTAssertNotNil(model.touchIDUnavailableMessage)

        model.setTouchIDEnabled(true)
        XCTAssertFalse(state.settings.touchIDEnabled)
        XCTAssertTrue(saved.isEmpty)
    }

    func testStartAtLoginRegistersAndUnregisters() {
        let model = makeModel()
        model.setStartAtLogin(true)
        XCTAssertEqual(loginItem.registerCalls, 1)
        XCTAssertTrue(model.startAtLogin)
        XCTAssertTrue(state.settings.startAtLogin)
        XCTAssertNil(model.startAtLoginError)

        model.setStartAtLogin(false)
        XCTAssertEqual(loginItem.unregisterCalls, 1)
        XCTAssertFalse(model.startAtLogin)
        XCTAssertEqual(saved.last?.startAtLogin, false)
    }

    func testStartAtLoginFailureShowsErrorAndStaysOff() {
        loginItem.registerError = LoginItemFailure()
        let model = makeModel()
        model.setStartAtLogin(true)

        XCTAssertFalse(model.startAtLogin)
        XCTAssertFalse(state.settings.startAtLogin)
        XCTAssertEqual(model.startAtLoginError?.contains("Operation not permitted"), true)
    }

    func testClipboardChoiceIsSaved() {
        let model = makeModel()
        model.setClipboardSeconds(120)
        XCTAssertEqual(state.settings.clipboardSeconds, 120)
        XCTAssertEqual(saved.last?.clipboardSeconds, 120)

        model.setClipboardSeconds(45)
        XCTAssertEqual(state.settings.clipboardSeconds, 120)
        XCTAssertEqual(SettingsModel.clipboardOptions, [30, 60, 90, 120, 300])
    }

    func testLockAndSyncSelectedAccount() {
        var synced: [String] = []
        state.onSyncAccount = { synced.append($0) }
        let model = makeModel()
        model.selectedAccountId = "a1"

        model.syncSelected()
        XCTAssertEqual(synced, ["a1"])

        model.lockSelected()
        XCTAssertEqual(vault.lockedAccountIds, ["a1"])
        XCTAssertEqual(state.accounts.first { $0.id == "a1" }?.unlocked, false)
    }
}
