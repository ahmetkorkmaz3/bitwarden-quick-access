import AppKit

/// When the app is active and when it gives the focus back.
///
/// The app's own normal windows (login, unlock, settings) activate the app when they open.
/// When one of them closes, the app stays active while another one of them, or the panel,
/// is on screen. When none is, the app that was active before the first window opened is
/// activated again (or the app deactivates), so no window-less app stays active.
///
/// One instance is shared by `AccountWindows` and `SettingsWindowController`. The tests
/// inject the window check and the activation calls.
@MainActor
final class WindowActivation {
    /// True when one of the app's own normal windows is on screen.
    var hasVisibleOwnWindow: @MainActor () -> Bool
    /// The search panel counts too (it is not a normal window).
    var isPanelVisible: @MainActor () -> Bool = { false }
    private let activateApp: @MainActor () -> Void
    private let restore: @MainActor (NSRunningApplication?) -> Void
    private let frontmostApp: @MainActor () -> NSRunningApplication?
    private var previousApp: NSRunningApplication?
    /// The check that runs one turn after a close (the tests await it).
    private(set) var pendingCheck: Task<Void, Never>?

    init(
        hasVisibleOwnWindow: @escaping @MainActor () -> Bool = { WindowActivation.hasVisibleOwnWindow(in: NSApp.windows) },
        activateApp: @escaping @MainActor () -> Void = { NSApp.activate(ignoringOtherApps: true) },
        restore: @escaping @MainActor (NSRunningApplication?) -> Void = WindowActivation.restoreSystem,
        frontmostApp: @escaping @MainActor () -> NSRunningApplication? = { NSWorkspace.shared.frontmostApplication }
    ) {
        self.hasVisibleOwnWindow = hasVisibleOwnWindow
        self.activateApp = activateApp
        self.restore = restore
        self.frontmostApp = frontmostApp
    }

    /// The own normal windows: titled windows that are not panels (the search panel, the
    /// "Copied" note and alerts are panels or borderless).
    static func hasVisibleOwnWindow(in windows: [NSWindow]) -> Bool {
        windows.contains { window in
            window.isVisible && window.styleMask.contains(.titled) && !(window is NSPanel)
        }
    }

    /// Activates the previous app, or deactivates this one.
    static func restoreSystem(_ previousApp: NSRunningApplication?) {
        if let previousApp, !previousApp.isTerminated {
            previousApp.activate()
        } else {
            NSApp.deactivate()
        }
    }

    /// An own window opens (or comes to the front): remember the app that was active, then
    /// activate this app.
    func windowWillOpen() {
        let front = frontmostApp()
        if let front, front.processIdentifier != ProcessInfo.processInfo.processIdentifier {
            previousApp = front
        }
        activateApp()
    }

    /// An own window closed. The check waits one turn: the closing window is still on
    /// screen now, and a window that closes to open the next one (unlock to login) must not
    /// hide the app in between.
    func windowDidClose() {
        pendingCheck = Task { @MainActor [weak self] in
            guard let self, !hasVisibleOwnWindow(), !isPanelVisible() else { return }
            restore(previousApp)
            previousApp = nil
        }
    }
}
