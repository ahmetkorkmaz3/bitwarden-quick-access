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

    /// Values outside the settings window's choices fall back to the defaults.
    func testInvalidValuesFallBackToDefaults() {
        defaults.set(7, forKey: Settings.Key.lockTimeoutMinutes)
        defaults.set(0, forKey: Settings.Key.clipboardSeconds)
        XCTAssertEqual(Settings.load(from: defaults).lockTimeoutMinutes, 15)
        XCTAssertEqual(Settings.load(from: defaults).clipboardSeconds, 90)

        defaults.set(-1, forKey: Settings.Key.lockTimeoutMinutes)
        defaults.set(100_000, forKey: Settings.Key.clipboardSeconds)
        XCTAssertEqual(Settings.load(from: defaults).lockTimeoutMinutes, 15)
        XCTAssertEqual(Settings.load(from: defaults).clipboardSeconds, 90)

        defaults.set("a", forKey: Settings.Key.lockTimeoutMinutes)
        defaults.set(Data([1, 2]), forKey: Settings.Key.hotkey)
        XCTAssertEqual(Settings.load(from: defaults).lockTimeoutMinutes, 15)
        XCTAssertEqual(Settings.load(from: defaults).hotkey, .defaultCombo)

        for minutes in Settings.lockTimeoutOptions {
            defaults.set(minutes, forKey: Settings.Key.lockTimeoutMinutes)
            XCTAssertEqual(Settings.load(from: defaults).lockTimeoutMinutes, minutes)
        }
        for seconds in Settings.clipboardOptions {
            defaults.set(seconds, forKey: Settings.Key.clipboardSeconds)
            XCTAssertEqual(Settings.load(from: defaults).clipboardSeconds, seconds)
        }
    }

    func testCopyTOTPAfterFillDefaultsOn() {
        XCTAssertTrue(Settings().copyTOTPAfterFill)
        XCTAssertTrue(Settings.load(from: defaults).copyTOTPAfterFill)
        XCTAssertEqual(Settings.Key.copyTOTPAfterFill, "copyTOTPAfterFill")

        var settings = Settings()
        settings.copyTOTPAfterFill = false
        settings.save(to: defaults)
        XCTAssertFalse(Settings.load(from: defaults).copyTOTPAfterFill)

        settings.copyTOTPAfterFill = true
        settings.save(to: defaults)
        XCTAssertTrue(Settings.load(from: defaults).copyTOTPAfterFill)
    }
}
