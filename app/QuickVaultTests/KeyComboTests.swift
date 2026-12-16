import AppKit
import Carbon.HIToolbox
import XCTest
@testable import QuickVault

final class KeyComboTests: XCTestCase {
    func testDefaultIsCmdShiftSpace() {
        let combo = KeyCombo.defaultCombo
        XCTAssertEqual(combo.keyCode, UInt32(kVK_Space))
        XCTAssertEqual(combo.modifiers, [.command, .shift])
        XCTAssertTrue(combo.isValid)
        XCTAssertEqual(Settings().hotkey, combo)
    }

    func testDisplayString() {
        XCTAssertEqual(KeyCombo.defaultCombo.displayString, "⇧⌘Space")
        // The order of the symbols is the system's: Control, Option, Shift, Command.
        let all = KeyCombo(keyCode: UInt32(kVK_F5), modifiers: [.command, .shift, .option, .control])
        XCTAssertEqual(all.displayString, "⌃⌥⇧⌘F5")
        XCTAssertEqual(KeyCombo(keyCode: UInt32(kVK_Return), modifiers: [.option]).displayString, "⌥↩")
        XCTAssertEqual(KeyCombo(keyCode: UInt32(kVK_LeftArrow), modifiers: [.control]).displayString, "⌃←")
    }

    func testComboWithoutModifierIsInvalid() {
        XCTAssertFalse(KeyCombo(keyCode: UInt32(kVK_Space), modifiers: []).isValid)
        // Caps Lock, Fn and the like are not modifiers of a shortcut.
        XCTAssertFalse(KeyCombo(keyCode: UInt32(kVK_Space), modifiers: [.capsLock, .function]).isValid)
        XCTAssertTrue(KeyCombo(keyCode: UInt32(kVK_Space), modifiers: [.control]).isValid)

        // An invalid stored value does not decode: the settings fall back to the default.
        let data = try! JSONEncoder().encode(KeyCombo(keyCode: UInt32(kVK_Space), modifiers: []))
        XCTAssertThrowsError(try JSONDecoder().decode(KeyCombo.self, from: data))
    }

    func testCodableRoundTrip() throws {
        for combo in [
            KeyCombo.defaultCombo,
            KeyCombo(keyCode: UInt32(kVK_ANSI_V), modifiers: [.command, .option]),
            KeyCombo(keyCode: UInt32(kVK_F12), modifiers: [.control, .shift]),
        ] {
            let data = try JSONEncoder().encode(combo)
            XCTAssertEqual(try JSONDecoder().decode(KeyCombo.self, from: data), combo)
        }
    }
}
