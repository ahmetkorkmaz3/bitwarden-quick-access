import AppKit
import SwiftUI
import os

/// Shows and hides the search panel.
///
/// The panel is made once, at launch, and kept hidden: showing it only moves it on screen
/// and gives it the keyboard (the plan's 50 ms target from the shortcut). Esc and a loss
/// of the keyboard (`resignKey`) hide it. Each show restarts the vault's idle timers
/// (`vault.touch()`).
@MainActor
final class PanelController {
    let panel: SearchPanel
    private let appState: AppState
    let content: SearchModel

    /// The `PanelShow` interval (Instruments, Points of Interest) runs from the call of
    /// `show()`, which the shortcut's handler makes in the same turn of the run loop as
    /// the key press, to the end of the first display of the panel.
    private static let signposter = OSSignposter(
        subsystem: "org.quickvault.QuickVault", category: .pointsOfInterest)

    init(appState: AppState) {
        self.appState = appState
        panel = SearchPanel()
        content = SearchModel(appState: appState)
        let host = NSHostingView(rootView: SearchView(model: content))
        host.frame = NSRect(origin: .zero, size: SearchPanel.size)
        host.autoresizingMask = [.width, .height]
        panel.contentView = host
        // Build the SwiftUI content now, at launch, so the first show is fast and the search
        // field exists.
        host.layoutSubtreeIfNeeded()
        panel.onCancel = { [weak self] in self?.hide() }
        panel.onResignKey = { [weak self] in self?.panelDidResignKey() }
        panel.onShortcut = { [weak content] shortcut in content?.handle(shortcut) ?? false }
    }

    /// A click in another app hides the panel. A window of this app that takes the
    /// keyboard (the reprompt or large type windows of later tasks) keeps it. The new key
    /// window is known only on the next turn of the run loop.
    private func panelDidResignKey() {
        let showsBefore = showCount
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            // A show after the resign wins (the menu's "Open QuickVault").
            guard self.showCount == showsBefore else { return }
            if let key = NSApp.keyWindow, key !== self.panel { return }
            self.hide()
        }
    }

    var isVisible: Bool { panel.isVisible }

    /// Counts the calls of `show()`.
    private var showCount = 0

    func toggle() {
        if isVisible { hide() } else { show() }
    }

    func show() {
        let interval = Self.signposter.beginInterval("PanelShow")
        showCount &+= 1
        if !isVisible {
            // Read the accounts and repeat the search: an item may have changed since the
            // last show.
            content.refresh()
        }
        if !isVisible, let screen = NSScreen.main ?? NSScreen.screens.first {
            panel.setFrame(SearchPanel.frame(on: screen), display: false)
        }
        // `makeKeyAndOrderFront` of a `.nonactivatingPanel` gives it the keyboard without
        // activating the app: the frontmost app does not change.
        panel.makeKeyAndOrderFront(nil)
        // Give the keyboard to the search field now, in AppKit: the SwiftUI focus state
        // does not reach a field in a non-activating panel.
        // SwiftUI makes the field in the first layout (done in `init`; this call costs nothing
        // when the layout is clean).
        panel.contentView?.layoutSubtreeIfNeeded()
        if let field = content.searchField {
            panel.makeFirstResponder(field)
        }
        panel.displayIfNeeded()
        Self.signposter.endInterval("PanelShow", interval)
        appState.vault.touch()
    }

    func hide() {
        guard isVisible else { return }
        panel.orderOut(nil)
        content.panelDidHide()
    }
}
