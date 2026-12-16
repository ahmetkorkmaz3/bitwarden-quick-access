import AppKit
import XCTest
@testable import QuickVault

final class SettingsTests: XCTestCase {
    private var suiteName = ""
    private var defaults: UserDefaults!

    override func setUp() {
        super.setUp()
        suiteName = "org.quickvault.tests.\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suiteName)
    }

    override func tearDown() {
        defaults.removePersistentDomain(forName: suiteName)
        defaults = nil
        super.tearDown()
    }

    /// The defaults of the plan's Global Constraints.
    func testDefaults() {
        let settings = Settings.load(from: defaults)

        XCTAssertEqual(settings.hotkey.keyCode, 49)  // kVK_Space (Carbon Events.h)
        XCTAssertEqual(settings.hotkey.modifiers, [.command, .shift])
        XCTAssertEqual(settings.hotkey, KeyCombo.defaultCombo)
        XCTAssertEqual(settings.lockTimeoutMinutes, 15)
        XCTAssertEqual(settings.clipboardSeconds, 90)
        XCTAssertFalse(settings.touchIDEnabled)
        XCTAssertFalse(settings.startAtLogin)
        XCTAssertEqual(settings, Settings())
    }

    func testRoundTrip() {
        var settings = Settings()
        settings.hotkey = KeyCombo(keyCode: 9, modifiers: [.command, .option])  // kVK_ANSI_V
        settings.lockTimeoutMinutes = 60
        settings.clipboardSeconds = 30
        settings.touchIDEnabled = true
        settings.startAtLogin = true

        settings.save(to: defaults)
        let loaded = Settings.load(from: defaults)

        XCTAssertEqual(loaded, settings)
        XCTAssertEqual(loaded.hotkey.modifiers, [.command, .option])
    }
}
