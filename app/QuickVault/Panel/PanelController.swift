import AppKit
import Combine
import SwiftUI
import os

/// Shows and hides the search panel.
///
/// The panel is made once, at launch, and kept hidden: showing it only moves it on screen
/// and gives it the keyboard (the plan's 50 ms target from the shortcut). Esc and a loss
/// of the keyboard (`resignKey`) hide it. Each show first runs the idle check
/// (`idleCheck`, `vault.tick()`), then restarts the vault's idle timers (`vault.touch()`).
@MainActor
final class PanelController {
    let panel: SearchPanel
    private let appState: AppState
    let content: SearchModel
    /// Runs after each hide (`ItemActions.panelDidHide`: closes the prompt and large type).
    var onHide: () -> Void = {}
    /// The app's key window. The tests replace it.
    var keyWindowProvider: () -> NSWindow? = { NSApp.keyWindow }
    /// True while an own check runs that may take the keyboard from the panel (the reprompt:
    /// the system Touch ID dialog or the password window). A loss of the keyboard then keeps
    /// the panel (I-1).
    var isAuxiliaryBusy: () -> Bool = { false }
    /// The idle check (`LockMonitor.tick`). It runs at each show, before `vault.touch()`, so
    /// an idle timeout that ended locks the account instead of a restart (M-1).
    var idleCheck: () -> Void = {}
    /// Reads the frontmost app and the browser's page URL at each show. The fill reads the
    /// page URL again with it.
    let contextReader: any ContextReading
    /// The read of the page URL of the current show. A hide cancels it.
    private var pageURLTask: Task<Void, Never>?

    /// The `PanelShow` interval (Instruments, Points of Interest) runs from the call of
    /// `show()`, which the shortcut's handler makes in the same turn of the run loop as
    /// the key press, to the end of the first display of the panel.
    private static let signposter = OSSignposter(
        subsystem: "org.quickvault.QuickVault", category: .pointsOfInterest)

    init(appState: AppState, contextReader: any ContextReading = SystemContextReader()) {
        self.appState = appState
        self.contextReader = contextReader
        panel = SearchPanel()
        content = SearchModel(appState: appState)
        let host = NSHostingView(rootView: SearchView(model: content))
        host.frame = NSRect(x: 0, y: 0, width: SearchPanel.width, height: content.preferredHeight)
        host.autoresizingMask = [.width, .height]
        panel.contentView = host
        // Build the SwiftUI content now, at launch, so the first show is fast and the search
        // field exists.
        host.layoutSubtreeIfNeeded()
        // Esc closes the unlock screen, the menu, the shortcut list or the detail first
        // (Plan 6). With nothing open it hides the panel.
        panel.onCancel = { [weak self] in
            guard let self else { return }
            if self.content.handleEscape() {
                self.focusSearchField()
            } else {
                self.hide()
            }
        }
        panel.onResignKey = { [weak self] in self?.panelDidResignKey() }
        panel.onShortcut = { [weak content] shortcut in content?.handle(shortcut) ?? false }
        content.onUnlockFinished = { [weak self] in self?.focusSearchField() }
        content.onUnlockAttemptEnded = { [weak self] in
            DispatchQueue.main.async {
                guard let self, self.isVisible else { return }
                // The unlock screen's field keeps the first responder of the panel.
                self.panel.makeKeyAndOrderFront(nil)
            }
        }
        // The panel is as high as its content. The new height is read after the change.
        heightSubscription = content.objectWillChange
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.contentHeightDidChange(self.content.preferredHeight)
                }
            }
    }

    private var heightSubscription: AnyCancellable?

    /// Sets the panel's height to `height`. The top edge stays where it is. The resize is
    /// not animated: an animation on each keystroke would make typing lag.
    func contentHeightDidChange(_ height: CGFloat) {
        var frame = panel.frame
        guard abs(frame.height - height) > 0.5 else { return }
        frame.origin.y = frame.maxY - height
        frame.size.height = height
        panel.setFrame(frame, display: isVisible)
    }

    /// Gives the keyboard back to the search field, after SwiftUI made the new layout.
    private func focusSearchField() {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.isVisible else { return }
            self.panel.makeKeyAndOrderFront(nil)
            self.panel.contentView?.layoutSubtreeIfNeeded()
            if let field = self.content.searchField, field.isEnabled {
                self.panel.makeFirstResponder(field)
            }
        }
    }

    /// A click in another app hides the panel. A window of this app that takes the
    /// keyboard (the reprompt or large type window) keeps it. The new key window is known
    /// only on the next turn of the run loop.
    private func panelDidResignKey() {
        hideOnNextTurnUnlessOwnWindowIsKey()
    }

    /// An own window (reprompt, large type) closed (R11).
    /// - `lostKey` false: the user closed it (Esc, a click, Cancel, OK). The panel takes the
    ///   keyboard back and the search field gets the focus.
    /// - `lostKey` true: another window took the keyboard. When it is not the panel or
    ///   another own window (a click in another app), the panel hides.
    func auxiliaryWindowDidClose(lostKey: Bool) {
        guard isVisible else { return }
        if lostKey {
            hideOnNextTurnUnlessOwnWindowIsKey()
        } else {
            panel.makeKeyAndOrderFront(nil)
            if let field = content.searchField { panel.makeFirstResponder(field) }
        }
    }

    /// Hides the panel on the next turn when no window of this app is key. The panel counts:
    /// when it took the keyboard back meanwhile (an own window closed and gave it back), a
    /// late check must not hide it (Task 6 rereview Minor 2).
    private func hideOnNextTurnUnlessOwnWindowIsKey() {
        let showsBefore = showCount
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            // A show after the resign wins (the menu's "Open QuickVault").
            guard self.showCount == showsBefore else { return }
            // A reprompt runs: the system Touch ID dialog (not a window of this app) has the
            // keyboard. A hide now would cancel the check (I-1). When it ends, the panel takes
            // the keyboard back, or hides on a lock (R11).
            if self.isAuxiliaryBusy() { return }
            // The panel's unlock screen waits for the system Touch ID dialog (Plan 6).
            if self.content.unlock?.isBusy == true { return }
            // The panel or another window of this app has the keyboard: keep the panel.
            if self.keyWindowProvider() != nil { return }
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
        let perf = Perf.begin("PanelShow")
        showCount &+= 1
        // An idle timeout that ended since the last 30 s tick locks now. `touch()` below would
        // restart it (M-1).
        idleCheck()
        if !isVisible {
            // The target is read before the panel takes the keyboard. The panel does not
            // activate the app, so the frontmost app stays the target.
            let target = contextReader.frontmostTarget()
            // Read the accounts and repeat the search with the app context: an item may have
            // changed since the last show.
            content.panelDidShow(target: target)
            readPageURL(of: target)
        }
        if !isVisible, let screen = NSScreen.main ?? NSScreen.screens.first {
            panel.setFrame(
                SearchPanel.frame(on: screen, contentHeight: content.preferredHeight), display: false)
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
        Perf.end(perf)
        appState.vault.touch()
    }

    /// A browser: reads the active tab URL in a task. The panel does not wait for it.
    private func readPageURL(of target: FillTarget?) {
        pageURLTask?.cancel()
        pageURLTask = nil
        guard let target, target.browser != nil else { return }
        let reader = contextReader
        pageURLTask = Task { [weak self] in
            let url = await reader.pageURL(for: target)
            guard !Task.isCancelled else { return }
            self?.content.pageURLDidLoad(url, for: target)
        }
    }

    func hide() {
        guard isVisible else { return }
        pageURLTask?.cancel()
        pageURLTask = nil
        panel.orderOut(nil)
        content.panelDidHide()
        onHide()
    }
}
