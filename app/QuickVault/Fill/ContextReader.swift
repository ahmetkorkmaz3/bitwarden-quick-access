import AppKit
import ApplicationServices
import os

/// Reads where the user works: the frontmost app and, for a browser, the active tab URL.
@MainActor
protocol ContextReading {
    /// The frontmost app, or `nil` when it is QuickVault itself or unknown. Synchronous and
    /// short: it runs inside the panel's 50 ms show budget.
    func frontmostTarget() -> FillTarget?
    /// The URL of the active tab of `target` (a browser), or `nil`. Only `http` and `https`
    /// count. It can take up to `SystemContextReader.pageURLTimeout`.
    func pageURL(for target: FillTarget) async -> URL?
}

/// The real `ContextReading`: `NSWorkspace` and Accessibility.
///
/// - The page URL comes from the browser's focused window only: its web area's URL, else
///   its address field. A script's "front window" can be another window (trial, Plan 4).
/// - The Accessibility reads run on one serial queue, never on the main thread. After
///   `pageURLTimeout` or on any error the result is `nil`.
/// - URLs are never logged.
@MainActor
final class SystemContextReader: ContextReading {
    /// How long `pageURL(for:)` waits for the browser.
    nonisolated static let pageURLTimeout: DispatchTimeInterval = .milliseconds(500)
    /// The depth limit of the Accessibility search for a toolbar and its address field.
    nonisolated static let accessibilityDepth = 6
    /// How deep below the window the web area may be (browsers nest it in many groups).
    nonisolated static let webAreaDepth = 20

    /// The one serial queue of the Accessibility reads.
    private nonisolated static let queue = DispatchQueue(
        label: "org.quickvault.QuickVault.context", qos: .userInitiated)

    /// The bundle paths of the apps that can open `https` URLs, read once per run of the app.
    /// A `static let` is set up once and is safe to read from any thread.
    private nonisolated static let systemWebBrowserPaths: Set<String> = {
        guard let probe = URL(string: "https://example.com") else { return [] }
        return Set(NSWorkspace.shared.urlsForApplications(toOpen: probe).map {
            $0.standardizedFileURL.path
        })
    }()

    private let frontmostApp: () -> NSRunningApplication?
    private let webBrowserPaths: () -> Set<String>

    /// - Parameters:
    ///   - frontmostApp: the frontmost app. The tests replace it.
    ///   - webBrowserPaths: the bundle paths of the apps that open `https` URLs. The tests
    ///     replace it. The default reads the system list once per run of the app.
    init(
        frontmostApp: @escaping () -> NSRunningApplication? = {
            NSWorkspace.shared.frontmostApplication
        },
        webBrowserPaths: (() -> Set<String>)? = nil
    ) {
        self.frontmostApp = frontmostApp
        if let webBrowserPaths {
            self.webBrowserPaths = webBrowserPaths
        } else {
            self.webBrowserPaths = { Self.systemWebBrowserPaths }
            // Read the list now, off the main thread, so that the first panel show does not
            // wait for it (50 ms budget). A show before the read ends waits for it.
            DispatchQueue.global(qos: .utility).async { _ = Self.systemWebBrowserPaths }
        }
    }

    func frontmostTarget() -> FillTarget? {
        guard let app = frontmostApp() else { return nil }
        // QuickVault itself (its own window has the keyboard): no target.
        if app.processIdentifier == ProcessInfo.processInfo.processIdentifier { return nil }
        if let own = Bundle.main.bundleIdentifier, app.bundleIdentifier == own { return nil }
        let bundleId = app.bundleIdentifier
        return FillTarget(
            pid: app.processIdentifier, bundleId: bundleId, appName: app.localizedName,
            browser: browser(of: app))
    }

    /// The listed browser kind of `app`, else `.other` when it opens `https` URLs (a browser
    /// that is not in the list: a fill always asks), else `nil` (a native app).
    private func browser(of app: NSRunningApplication) -> Browser? {
        if let bundleId = app.bundleIdentifier, let kind = Browser.kind(bundleId: bundleId) {
            return kind
        }
        guard let path = app.bundleURL?.standardizedFileURL.path else { return nil }
        return webBrowserPaths().contains(path) ? .other : nil
    }

    func pageURL(for target: FillTarget) async -> URL? {
        // Only the listed browsers: an `.other` browser's URL is not read (a fill always asks).
        guard let bundleId = target.bundleId, let browser = Browser.kind(bundleId: bundleId)
        else { return nil }
        let pid = target.pid
        switch browser {
        case .safari, .chromium, .firefox:
            // Only the focused window counts: a browser's "front window" for scripts can be
            // another window (a page on another site would then match or not match the item).
            let raw = await Self.run {
                Self.focusedPageURL(pid: pid, enablesWebTree: browser == .chromium)?.absoluteString
            }
            return raw.flatMap { URL(string: $0) }
        case .other:
            return nil
        }
    }

    /// The page of the focused window: the URL of its web area (the page the user sees), else
    /// the text of its address field (a browser can hide the `https://`). `nil` when neither
    /// is an `http` or `https` address with a host.
    nonisolated static func focusedPageURL(webArea: URL?, addressField: String?) -> URL? {
        if let webArea {
            return webURL(from: webArea.absoluteString, addsScheme: false)
        }
        guard let text = addressField?.trimmingCharacters(in: .whitespacesAndNewlines),
              !text.contains(where: \.isWhitespace)
        else { return nil }
        return webURL(from: text, addsScheme: true)
    }

    /// The URL of `raw` when it is an `http` or `https` address with a host, else `nil`.
    /// `addsScheme`: an address without a scheme (Firefox hides `https://`) gets `https://`.
    nonisolated static func webURL(from raw: String, addsScheme: Bool) -> URL? {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        if addsScheme, !text.contains("://"), hasNoScheme(text) {
            text = "https://" + text
        }
        guard let url = URL(string: text), let scheme = url.scheme?.lowercased(),
            scheme == "http" || scheme == "https", url.host?.isEmpty == false
        else { return nil }
        return url
    }

    /// True when `text` starts with a host, not a scheme: no `:`, or a port after the
    /// first `:` (`localhost:3000`). `about:blank` has a scheme.
    private nonisolated static func hasNoScheme(_ text: String) -> Bool {
        guard let colon = text.firstIndex(of: ":") else { return true }
        return text[text.index(after: colon)...].first?.isNumber == true
    }

    // MARK: Off the main thread

    /// Runs `work` on `queue` and returns its result, or `nil` after `pageURLTimeout`
    /// (whichever comes first). A late result is dropped.
    private nonisolated static func run(
        _ work: @escaping @Sendable () -> String?
    ) async -> String? {
        await withCheckedContinuation { (continuation: CheckedContinuation<String?, Never>) in
            let resumed = OSAllocatedUnfairLock(initialState: false)
            let finish: @Sendable (String?) -> Void = { value in
                let first = resumed.withLock { done -> Bool in
                    defer { done = true }
                    return !done
                }
                if first { continuation.resume(returning: value) }
            }
            queue.async { finish(work()) }
            DispatchQueue.global(qos: .userInitiated).asyncAfter(
                deadline: .now() + pageURLTimeout
            ) { finish(nil) }
        }
    }

    // MARK: The focused window (Accessibility)

    /// Chromium builds the web page's tree only for an assistive client. These attributes ask
    /// for it (`AXManualAccessibility` for Chromium apps, `AXEnhancedUserInterface` as a
    /// screen reader does). Other apps refuse them: the result does not matter.
    nonisolated static func enableWebTree(_ app: AXUIElement) {
        _ = AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        _ = AXUIElementSetAttributeValue(app, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
    }

    /// The page URL of the focused window of `pid`, with `focusedPageURL(webArea:addressField:)`.
    /// `nil` without the Accessibility permission or when nothing is found.
    private nonisolated static func focusedPageURL(pid: pid_t, enablesWebTree: Bool) -> URL? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.4)
        if enablesWebTree { enableWebTree(app) }
        guard let window = element(attribute(kAXFocusedWindowAttribute, of: app)) else {
            return nil
        }
        AXUIElementSetMessagingTimeout(window, 0.4)
        // The web area of the active tab. A tree that is still being built has none yet.
        var webArea: URL?
        if let area = descendants(
            of: window, role: "AXWebArea", depth: 0, maxDepth: webAreaDepth, firstLevelOnly: true
        ).first {
            webArea = attribute(kAXURLAttribute, of: area.element).flatMap { value -> URL? in
                CFGetTypeID(value) == CFURLGetTypeID() ? (value as! URL) : nil
            }
        }
        // The address field: the first text field of a toolbar.
        var address: String?
        if webArea == nil {
            for toolbar in descendants(of: window, role: kAXToolbarRole as String, depth: 0) {
                if let field = descendants(
                    of: toolbar.element, role: kAXTextFieldRole as String, depth: toolbar.depth
                ).first {
                    address = attribute(kAXValueAttribute, of: field.element) as? String
                    break
                }
            }
        }
        return focusedPageURL(webArea: webArea, addressField: address)
    }

    /// The elements with `role` below `root` (which is at `depth`), breadth first, down to
    /// `accessibilityDepth` levels below the window. The search does not go below a match.
    private nonisolated static func descendants(
        of root: AXUIElement, role: String, depth: Int, maxDepth: Int = accessibilityDepth,
        firstLevelOnly: Bool = false
    ) -> [(element: AXUIElement, depth: Int)] {
        var matches: [(element: AXUIElement, depth: Int)] = []
        var level = children(of: root)
        var levelDepth = depth + 1
        while !level.isEmpty, levelDepth <= maxDepth {
            var next: [AXUIElement] = []
            for child in level {
                if attribute(kAXRoleAttribute, of: child) as? String == role {
                    matches.append((child, levelDepth))
                } else {
                    next.append(contentsOf: children(of: child))
                }
            }
            // `firstLevelOnly`: stop at the first level with a match (the tree can be large).
            if firstLevelOnly, !matches.isEmpty { break }
            level = next
            levelDepth += 1
        }
        return matches
    }

    private nonisolated static func children(of element: AXUIElement) -> [AXUIElement] {
        (attribute(kAXChildrenAttribute, of: element) as? [AnyObject] ?? []).compactMap {
            Self.element($0)
        }
    }

    private nonisolated static func attribute(_ name: String, of element: AXUIElement) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success
        else { return nil }
        return value
    }

    private nonisolated static func element(_ value: CFTypeRef?) -> AXUIElement? {
        guard let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }
}
