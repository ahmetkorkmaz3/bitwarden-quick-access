import AppKit
import Carbon.HIToolbox
import XCTest
@testable import QuickVault

final class HotKeyTests: XCTestCase {
    /// A combo no app uses, so the first registration succeeds on any Mac.
    private let rareCombo = KeyCombo(keyCode: UInt32(kVK_F19), modifiers: [.control, .option, .shift, .command])
    private let otherRareCombo = KeyCombo(keyCode: UInt32(kVK_F18), modifiers: [.control, .option, .shift, .command])

    @MainActor
    func testRegistrationFailureIsReported() throws {
        // Carbon refuses a second registration of the same combo in one process
        // (`eventHotKeyExistsErr`).
        let first = try HotKey(combo: rareCombo) {}
        defer { withExtendedLifetime(first) {} }

        var settings = Settings()
        settings.hotkey = rareCombo
        let state = AppState(vault: FakeVault(), settings: settings)

        XCTAssertFalse(state.registerHotkey())
        guard case .failed(let status) = state.hotkeyStatus else {
            return XCTFail("hotkeyStatus is \(state.hotkeyStatus)")
        }
        XCTAssertEqual(status, OSStatus(eventHotKeyExistsErr))

        do {
            _ = try HotKey(combo: rareCombo) {}
            XCTFail("the second registration succeeded")
        } catch {
            XCTAssertEqual(error, .registrationFailed(OSStatus(eventHotKeyExistsErr)))
        }
    }

    @MainActor
    func testRegistrationSucceedsAndReleases() throws {
        var settings = Settings()
        settings.hotkey = rareCombo
        let state = AppState(vault: FakeVault(), settings: settings)
        XCTAssertTrue(state.registerHotkey())
        XCTAssertEqual(state.hotkeyStatus, .registered)

        state.unregisterHotkey()
        XCTAssertEqual(state.hotkeyStatus, .notRegistered)
        // The combo is free again.
        XCTAssertNoThrow(try HotKey(combo: rareCombo) {})
    }

    @MainActor
    func testInvalidComboIsRefused() {
        XCTAssertThrowsError(try HotKey(combo: KeyCombo(keyCode: UInt32(kVK_F19), modifiers: [])) {}) { error in
            XCTAssertEqual(error as? HotKeyError, .invalidCombo)
        }
    }

    @MainActor
    func testChangeReplacesOldRegistration() throws {
        var settings = Settings()
        settings.hotkey = rareCombo
        let state = AppState(vault: FakeVault(), settings: settings)
        XCTAssertTrue(state.registerHotkey())

        try state.changeHotkey(to: otherRareCombo)
        XCTAssertEqual(state.settings.hotkey, otherRareCombo)
        XCTAssertEqual(state.hotkeyStatus, .registered)
        // The old combo is free, the new one is taken.
        XCTAssertNoThrow(try HotKey(combo: rareCombo) {})
        XCTAssertThrowsError(try HotKey(combo: otherRareCombo) {})
        state.unregisterHotkey()
    }

    @MainActor
    func testChangeFailureRestoresOld() throws {
        let taken = try HotKey(combo: otherRareCombo) {}
        defer { withExtendedLifetime(taken) {} }

        var settings = Settings()
        settings.hotkey = rareCombo
        let state = AppState(vault: FakeVault(), settings: settings)
        XCTAssertTrue(state.registerHotkey())

        XCTAssertThrowsError(try state.changeHotkey(to: otherRareCombo)) { error in
            XCTAssertEqual(error as? HotKeyError, .registrationFailed(OSStatus(eventHotKeyExistsErr)))
        }
        XCTAssertEqual(state.settings.hotkey, rareCombo)
        XCTAssertEqual(state.hotkeyStatus, .registered)
        // The old combo is registered again.
        XCTAssertThrowsError(try HotKey(combo: rareCombo) {})
        state.unregisterHotkey()
    }
}
