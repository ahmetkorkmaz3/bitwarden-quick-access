import Darwin

/// A browser whose active tab URL QuickVault can read.
enum Browser: Equatable, Sendable {
    /// Safari and Safari Technology Preview (AppleScript: `URL of front document`).
    case safari
    /// Chrome, Chromium, Edge, Brave, Arc, Vivaldi, Opera (AppleScript: `URL of active tab of
    /// front window`).
    case chromium
    /// Firefox and Zen have no AppleScript for the URL: Accessibility reads the address field.
    case firefox
    /// Another app that opens `https` URLs. Its URL is never read: a fill always asks.
    case other

    /// The browser of an app, or `nil` when the app is not in the list. Only the bundle
    /// ids of this list get Apple Events (Plan 4 constraint). It never returns `.other`:
    /// `SystemContextReader` picks `.other` for an unlisted app that opens `https` URLs.
    static func kind(bundleId: String) -> Browser? {
        switch bundleId {
        case "com.apple.Safari", "com.apple.SafariTechnologyPreview":
            .safari
        case "com.google.Chrome", "com.google.Chrome.beta", "com.google.Chrome.dev",
            "com.google.Chrome.canary", "org.chromium.Chromium", "com.microsoft.edgemac",
            "com.microsoft.edgemac.Beta", "com.microsoft.edgemac.Dev",
            "com.microsoft.edgemac.Canary", "com.brave.Browser", "company.thebrowser.Browser",
            "com.vivaldi.Vivaldi", "com.operasoftware.Opera":
            .chromium
        case "org.mozilla.firefox", "org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly",
            "app.zen-browser.zen":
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
    /// The browser kind, or `nil` when the app is not a browser (a native app).
    let browser: Browser?
}
