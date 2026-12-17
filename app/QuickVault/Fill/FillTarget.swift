import Darwin

/// A browser whose active tab URL QuickVault can read.
enum Browser: Equatable, Sendable {
    /// Safari and Safari Technology Preview (AppleScript: `URL of front document`).
    case safari
    /// Chrome, Edge, Brave, Arc, Vivaldi (AppleScript: `URL of active tab of front window`).
    case chromium
    /// Firefox has no AppleScript for the URL: Accessibility reads the address field.
    case firefox

    /// The browser of an app, or `nil` when the app is not a known browser. Only the bundle
    /// ids of this list get Apple Events (Plan 4 constraint).
    static func kind(bundleId: String) -> Browser? {
        switch bundleId {
        case "com.apple.Safari", "com.apple.SafariTechnologyPreview":
            .safari
        case "com.google.Chrome", "com.google.Chrome.canary", "com.microsoft.edgemac",
            "com.brave.Browser", "company.thebrowser.Browser", "com.vivaldi.Vivaldi":
            .chromium
        case "org.mozilla.firefox":
            .firefox
        default:
            nil
        }
    }
}

/// The app that was frontmost when the panel opened: the app a fill types into.
struct FillTarget: Equatable, Sendable {
    let pid: pid_t
    let bundleId: String?
    let appName: String?
    /// The browser kind, or `nil` when the app is not a known browser.
    let browser: Browser?
}
