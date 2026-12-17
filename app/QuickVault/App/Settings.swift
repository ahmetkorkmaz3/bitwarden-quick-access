import Foundation

/// The user's settings, kept in `UserDefaults`.
///
/// `UserDefaults` holds settings only: never item data, never a secret (plan, Global
/// Constraints). The defaults are the plan's: Cmd+Shift+Space, 15 minutes, 90 seconds, and
/// the TOTP code is copied after a fill.
struct Settings: Equatable, Sendable {
    var hotkey: KeyCombo = .defaultCombo
    var lockTimeoutMinutes: Int = 15
    var clipboardSeconds: Int = 90
    var touchIDEnabled: Bool = false
    var startAtLogin: Bool = false
    /// After a fill of an item with TOTP, the code is copied (the next page asks for it).
    var copyTOTPAfterFill: Bool = true

    /// The lock timeout choices of the settings window (Task 11), in minutes.
    static let lockTimeoutOptions = [1, 5, 15, 30, 60, 240]
    /// The clipboard clear choices of the settings window (Task 11), in seconds.
    static let clipboardOptions = [30, 60, 90, 120, 300]

    enum Key {
        static let hotkey = "hotkey"
        static let lockTimeoutMinutes = "lockTimeoutMinutes"
        static let clipboardSeconds = "clipboardSeconds"
        static let touchIDEnabled = "touchIDEnabled"
        static let startAtLogin = "startAtLogin"
        static let copyTOTPAfterFill = "copyTOTPAfterFill"
    }

    /// Reads the settings. A missing, unreadable or unknown value gives its default.
    static func load(from defaults: UserDefaults) -> Settings {
        var settings = Settings()
        if let data = defaults.data(forKey: Key.hotkey),
           let combo = try? JSONDecoder().decode(KeyCombo.self, from: data) {
            settings.hotkey = combo
        }
        if let minutes = defaults.object(forKey: Key.lockTimeoutMinutes) as? Int,
           lockTimeoutOptions.contains(minutes) {
            settings.lockTimeoutMinutes = minutes
        }
        if let seconds = defaults.object(forKey: Key.clipboardSeconds) as? Int,
           clipboardOptions.contains(seconds) {
            settings.clipboardSeconds = seconds
        }
        if let enabled = defaults.object(forKey: Key.touchIDEnabled) as? Bool {
            settings.touchIDEnabled = enabled
        }
        if let enabled = defaults.object(forKey: Key.startAtLogin) as? Bool {
            settings.startAtLogin = enabled
        }
        if let enabled = defaults.object(forKey: Key.copyTOTPAfterFill) as? Bool {
            settings.copyTOTPAfterFill = enabled
        }
        return settings
    }

    func save(to defaults: UserDefaults) {
        if let data = try? JSONEncoder().encode(hotkey) {
            defaults.set(data, forKey: Key.hotkey)
        }
        defaults.set(lockTimeoutMinutes, forKey: Key.lockTimeoutMinutes)
        defaults.set(clipboardSeconds, forKey: Key.clipboardSeconds)
        defaults.set(touchIDEnabled, forKey: Key.touchIDEnabled)
        defaults.set(startAtLogin, forKey: Key.startAtLogin)
        defaults.set(copyTOTPAfterFill, forKey: Key.copyTOTPAfterFill)
    }
}
