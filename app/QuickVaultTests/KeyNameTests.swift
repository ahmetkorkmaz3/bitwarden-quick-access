import Carbon.HIToolbox
import XCTest
@testable import QuickVault

final class KeyNameTests: XCTestCase {
    func testKeyNamesAreLocalized() {
        XCTAssertEqual(
            KeyCombo.defaultCombo.displayString, "⇧⌘" + String(localized: "Space", comment: "Key name"))
        XCTAssertEqual(
            KeyCombo(keyCode: UInt32(kVK_F5), modifiers: [.command]).displayString,
            "⌘" + String(localized: "F\(5)", comment: "Key name: function key"))
        XCTAssertEqual(
            KeyCombo(keyCode: 0x7F, modifiers: [.command]).displayString,
            "⌘" + String(localized: "Key \(127)", comment: "Key name: a key without a known name"))
    }
}
