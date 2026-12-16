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
    private let content = PanelContentModel()

    /// The `PanelShow` interval (Instruments, Points of Interest) runs from the call of
    /// `show()`, which the shortcut's handler makes in the same turn of the run loop as
    /// the key press, to the end of the first display of the panel.
    private static let signposter = OSSignposter(
        subsystem: "org.quickvault.QuickVault", category: .pointsOfInterest)

    init(appState: AppState) {
        self.appState = appState
        panel = SearchPanel()
        let host = NSHostingView(rootView: PanelContentView(model: content))
        host.frame = NSRect(origin: .zero, size: SearchPanel.size)
        host.autoresizingMask = [.width, .height]
        panel.contentView = host
        panel.onCancel = { [weak self] in self?.hide() }
        panel.onResignKey = { [weak self] in self?.hide() }
    }

    var isVisible: Bool { panel.isVisible }

    func toggle() {
        if isVisible { hide() } else { show() }
    }

    func show() {
        let interval = Self.signposter.beginInterval("PanelShow")
        if !isVisible, let screen = NSScreen.main ?? NSScreen.screens.first {
            panel.setFrame(SearchPanel.frame(on: screen), display: false)
        }
        // `makeKeyAndOrderFront` of a `.nonactivatingPanel` gives it the keyboard without
        // activating the app: the frontmost app does not change.
        panel.makeKeyAndOrderFront(nil)
        content.focusSearchField()
        panel.displayIfNeeded()
        Self.signposter.endInterval("PanelShow", interval)
        appState.vault.touch()
    }

    func hide() {
        guard isVisible else { return }
        panel.orderOut(nil)
    }
}

/// The state the panel content reads. Task 7 adds the search model.
@MainActor
final class PanelContentModel: ObservableObject {
    /// Changes on each show: the view moves the keyboard focus to the search field.
    @Published private(set) var focusRequest = 0
    @Published var query = ""

    func focusSearchField() { focusRequest &+= 1 }
}

/// The panel content: a search field for now. Task 7 adds the result list and the detail.
struct PanelContentView: View {
    @ObservedObject var model: PanelContentModel
    @FocusState private var searchFocused: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass")
                    .font(.title2)
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                TextField(String(localized: "Search vault"), text: $model.query)
                    .textFieldStyle(.plain)
                    .font(.title2)
                    .focused($searchFocused)
                    .accessibilityLabel(String(localized: "Search vault"))
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
            Divider()
            Spacer(minLength: 0)
        }
        .frame(width: SearchPanel.size.width, height: SearchPanel.size.height)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .defaultFocus($searchFocused, true)
        .onChange(of: model.focusRequest) { searchFocused = true }
        .onAppear { searchFocused = true }
    }
}
