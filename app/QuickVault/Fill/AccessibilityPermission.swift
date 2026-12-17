import AppKit
import ApplicationServices

/// The Accessibility permission that a fill needs.
/// The app never turns the permission on itself: the user does it in System Settings.
@MainActor
protocol AccessibilityChecking {
    /// True when the app has the Accessibility permission.
    var isTrusted: Bool { get }
    /// Shows the system prompt that asks for the permission.
    func requestPrompt()
    /// Opens the Accessibility page of System Settings.
    func openSettings()
}

/// The `AccessibilityChecking` of the app.
@MainActor
final class SystemAccessibility: AccessibilityChecking {
    private static let settingsURL =
        URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!

    init() {}

    var isTrusted: Bool {
        AXIsProcessTrusted()
    }

    func requestPrompt() {
        // The value of `kAXTrustedCheckOptionPrompt` (AXUIElement.h). Swift 6 refuses the
        // imported global var as shared mutable state, so the key is written out.
        let key = "AXTrustedCheckOptionPrompt"
        _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
    }

    func openSettings() {
        NSWorkspace.shared.open(Self.settingsURL)
    }
}
