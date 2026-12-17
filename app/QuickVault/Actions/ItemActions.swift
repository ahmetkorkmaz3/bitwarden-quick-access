import AppKit
import Combine
import QuickVaultCore

/// The actions on the selected item of the panel: copy, show or hide, large type, open URL
/// and copy the one-time code.
///
/// Each action:
/// 1. reads the value with `vault.reveal` (`.copy` to copy, `.display` to show, to open a
///    URL and for large type) or `vault.totp`;
/// 2. on `repromptRequired` asks `reprompt` (Touch ID first, then the master password) and,
///    when it is confirmed, calls the core once more;
/// 3. on `passwordHidden` does nothing and shows "Hidden by your organization" in the panel
///    (other errors show their fixed message);
/// 4. after a copy or an opened URL calls `vault.recordUse`;
/// 5. after a copy closes the panel at once and shows the short "Copied" note (`showCopied`,
///    a HUD near the panel). The panel closes first, so a ⌘V goes to the user's app.
///
/// The values are not logged and not kept: a copied value is on the pasteboard only, a
/// shown value in `SearchModel.revealed` or the large type window only.
@MainActor
final class ItemActions {
    private let appState: AppState
    private let model: SearchModel
    private let clipboard: Clipboard
    private let reprompt: any RepromptPresenting
    private let largeType: any LargeTypePresenting
    private let openURLHandler: (URL) -> Bool
    private let closePanel: () -> Void
    private let restorePanel: () -> Void
    private let showCopied: () -> Void
    /// The panel's note when the app stopped a reprompt before it ended (I-1).
    static let repromptInterruptedMessage = String(localized: "The check stopped before it ended. Try again.")

    /// True while an action runs (it may wait for the reprompt): a second action is dropped.
    private var isRunning = false
    private var accountsSubscription: AnyCancellable?

    init(
        appState: AppState, model: SearchModel, clipboard: Clipboard,
        reprompt: any RepromptPresenting, largeType: any LargeTypePresenting,
        openURL: @escaping (URL) -> Bool = { NSWorkspace.shared.open($0) },
        closePanel: @escaping () -> Void,
        restorePanel: @escaping () -> Void,
        showCopied: @escaping () -> Void
    ) {
        self.appState = appState
        self.model = model
        self.clipboard = clipboard
        self.reprompt = reprompt
        self.largeType = largeType
        self.openURLHandler = openURL
        self.closePanel = closePanel
        self.restorePanel = restorePanel
        self.showCopied = showCopied
        // `@Published` sends the new value before it is stored: `appState.accounts` still
        // holds the old one in the sink.
        accountsSubscription = appState.$accounts
            .dropFirst()
            .sink { [weak self] accounts in
                MainActor.assumeIsolated { self?.accountsWillChange(to: accounts) }
            }
    }

    /// Any change of the accounts (a lock, an idle lock, a sync, an unlock) closes the
    /// prompt and the large type: no value stays on screen for a locked account. When one
    /// of them was open, the panel must not stay on screen without the keyboard (R11):
    /// - an account locked (or went away), or the selected item's account is not open:
    ///   the panel hides;
    /// - otherwise the panel takes the keyboard back. It takes it before the window closes:
    ///   a key window that closes first leaves no key window, and the panel's resign-key
    ///   check would then hide it.
    private func accountsWillChange(to accounts: [AccountView]) {
        let wasOpen = reprompt.isOpen || largeType.isOpen
        guard wasOpen else {
            closeWindows()
            return
        }
        let openBefore = Set(appState.accounts.filter(\.unlocked).map(\.id))
        let openAfter = Set(accounts.filter(\.unlocked).map(\.id))
        let itemGone = currentItem.map { !openAfter.contains($0.accountId) } ?? false
        if !openBefore.isSubset(of: openAfter) || itemGone {
            closeWindows()
            closePanel()
        } else {
            restorePanel()
            closeWindows()
        }
    }

    /// Sets the panel's action hooks (`SearchModel.on...`).
    func connectHooks() {
        // The hooks pass the item of the key press: the action uses it, not the selection at
        // the time the task runs.
        model.onCopy = { [weak self] item, field in self?.run { await $0.copy(field: field, item: item) } }
        model.onCopyTOTP = { [weak self] item in self?.run { await $0.copyTOTP(item: item) } }
        model.onLargeType = { [weak self] item, field in
            self?.run { await $0.showLargeType(field: field, item: item) }
        }
        model.onOpenURL = { [weak self] item, index in self?.run { await $0.openURL(index: index, item: item) } }
        model.onToggleReveal = { [weak self] item, field in
            self?.run { await $0.toggleReveal(field: field, item: item) }
        }
    }

    /// The panel hid: close the prompt and the large type window.
    func panelDidHide() {
        closeWindows()
    }

    private func closeWindows() {
        reprompt.cancel()
        largeType.close()
    }

    private func run(_ action: @escaping @MainActor (ItemActions) async -> Void) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            await action(self)
        }
    }

    /// The selected item. An action without an `item` argument uses it.
    private var currentItem: ItemRef? { model.selectedRow?.item }

    // MARK: Actions

    func copy(field: FieldKey, item: ItemRef? = nil) async {
        await exclusive { [self] in
            guard let item = item ?? currentItem,
                  let value = await withReprompt(item, { [vault] () throws(UserFacingError) in
                      try vault.reveal(item, field: field, purpose: .copy)
                  })
            else { return }
            finishCopy(value, of: item)
        }
    }

    func copyTOTP(item: ItemRef? = nil) async {
        await exclusive { [self] in
            guard let item = item ?? currentItem,
                  let code = await withReprompt(item, { [vault] () throws(UserFacingError) in
                      try vault.totp(item)
                  })
            else { return }
            finishCopy(code.code, of: item)
        }
    }

    /// Shows the field in clear text, or hides it when it is shown.
    func toggleReveal(field: FieldKey, item: ItemRef? = nil) async {
        await exclusive { [self] in
            guard let item = item ?? currentItem else { return }
            if model.revealed[field] != nil {
                model.revealed[field] = nil
                return
            }
            guard let value = await withReprompt(item, { [vault] () throws(UserFacingError) in
                try vault.reveal(item, field: field, purpose: .display)
            }) else { return }
            // The selection may have changed meanwhile: show only on the same item.
            guard currentItem == item else { return }
            model.revealed[field] = value
        }
    }

    func showLargeType(field: FieldKey, item: ItemRef? = nil) async {
        await exclusive { [self] in
            guard let item = item ?? currentItem,
                  let value = await withReprompt(item, { [vault] () throws(UserFacingError) in
                      try vault.reveal(item, field: field, purpose: .display)
                  }),
                  // The selection may have changed during the reprompt.
                  currentItem == item
            else { return }
            largeType.show(value)
        }
    }

    /// Opens a URL of the item (`UriView.index`) in the default browser. Only http and
    /// https open (`webURL(from:)`).
    func openURL(index: UInt32, item: ItemRef? = nil) async {
        await exclusive { [self] in
            guard let item = item ?? currentItem,
                  let text = await withReprompt(item, { [vault] () throws(UserFacingError) in
                      try vault.reveal(item, field: .uri(index: index), purpose: .display)
                  })
            else { return }
            guard let url = Self.webURL(from: text) else {
                model.showNotice(String(localized: "Only web addresses (http and https) can be opened."))
                return
            }
            guard openURLHandler(url) else {
                model.showNotice(UserFacingError.other.message)
                return
            }
            recordUse(item)
            closePanel()
        }
    }

    // MARK: Helpers

    private var vault: any VaultAPI { appState.vault }

    private func exclusive(_ body: () async -> Void) async {
        guard !isRunning else { return }
        isRunning = true
        defer { isRunning = false }
        await body()
    }

    /// Runs `body`. On `repromptRequired` asks for the reprompt and runs it once more. Any
    /// error shows its fixed message in the panel and gives `nil`. A reprompt that the user
    /// cancelled gives `nil` and shows nothing. One that the app stopped shows a fixed message.
    /// The fill (`FillController`) uses it too.
    func withReprompt<Value>(
        _ item: ItemRef, _ body: () throws(UserFacingError) -> Value
    ) async -> Value? {
        do {
            return try body()
        } catch .repromptRequired {
            switch await reprompt.confirm(accountId: item.accountId) {
            case .granted:
                break
            case .declined:
                return nil
            case .interrupted:
                // The app stopped the check (not the user): no silent end while the panel
                // shows (I-1).
                if model.isShown { model.showNotice(Self.repromptInterruptedMessage) }
                return nil
            }
            // The grant also lets the detail show the one-time code.
            model.reloadTOTP()
            do {
                return try body()
            } catch {
                model.showNotice(error.message)
                return nil
            }
        } catch {
            model.showNotice(error.message)
            return nil
        }
    }

    private func finishCopy(_ value: String, of item: ItemRef) {
        clipboard.copy(value, clearAfter: .seconds(appState.settings.clipboardSeconds))
        recordUse(item)
        closePanel()
        showCopied()
    }

    /// The use only ranks the search: a failure is ignored.
    private func recordUse(_ item: ItemRef) {
        try? vault.recordUse(item)
    }

    // MARK: URL

    /// The URL to open for an item's URI: http and https only. A URI without a scheme gets
    /// `https://` ("example.com", "localhost:8080"). Any other scheme (javascript:, file:,
    /// data:, an app's own scheme) gives nil.
    static func webURL(from text: String) -> URL? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let candidate = hasScheme(trimmed) ? trimmed : "https://" + trimmed
        guard let components = URLComponents(string: candidate),
              let scheme = components.scheme?.lowercased(), scheme == "http" || scheme == "https",
              let host = components.host, !host.isEmpty
        else { return nil }
        return URL(string: candidate)
    }

    /// True when `text` starts with a URI scheme ("name:"). "host:port" is not a scheme.
    private static func hasScheme(_ text: String) -> Bool {
        guard let colon = text.firstIndex(of: ":") else { return false }
        let scheme = text[..<colon]
        guard let first = scheme.first, first.isASCII, first.isLetter,
              scheme.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "+-.".contains($0)) })
        else { return false }
        // "localhost:8080" and "example.com:443/path": a port follows, not a scheme part.
        let rest = text[text.index(after: colon)...]
        let port = rest.prefix { $0 != "/" && $0 != "?" && $0 != "#" }
        if !port.isEmpty, port.allSatisfy(\.isNumber), !rest.hasPrefix("//") { return false }
        return true
    }
}

/// The short HUD of the app: "Copied" near the panel's place after a copy (1 second), or a
/// fill's message at the screen's center when the panel is hidden. It never takes the
/// keyboard or the mouse and does not activate the app, so the user's app keeps the focus.
/// Its text is a fixed message, never item data.
@MainActor
final class CopiedHUD {
    static let duration: Duration = .seconds(1)
    /// How long a message stays: it is longer than "Copied" and must be read.
    static let messageDuration: Duration = .seconds(3)
    private static let minSize = NSSize(width: 160, height: 56)
    private static let maxTextWidth: CGFloat = 380
    private var window: NSPanel?
    private var label: NSTextField?
    private var hideTask: Task<Void, Never>?

    /// Shows "Copied" for `duration`.
    func show(near frame: NSRect) {
        show(String(localized: "Copied"), near: frame, for: Self.duration)
    }

    /// Shows `text` centred on `frame` for `duration`.
    func show(_ text: String, near frame: NSRect, for duration: Duration = messageDuration) {
        hideTask?.cancel()
        let window = self.window ?? makeWindow()
        self.window = window
        label?.stringValue = text
        window.setAccessibilityLabel(text)
        let size = fittingSize()
        window.setContentSize(size)
        window.setFrameOrigin(NSPoint(
            x: (frame.midX - size.width / 2).rounded(),
            y: (frame.midY - size.height / 2).rounded()))
        window.orderFrontRegardless()
        NSAccessibility.post(
            element: window, notification: .announcementRequested,
            userInfo: [.announcement: text])
        hideTask = Task { @MainActor [weak window] in
            try? await Task.sleep(for: duration)
            guard !Task.isCancelled else { return }
            window?.orderOut(nil)
        }
    }

    /// The window size for the label's text: at least `minSize`, the text wraps at
    /// `maxTextWidth`.
    private func fittingSize() -> NSSize {
        guard let label else { return Self.minSize }
        label.preferredMaxLayoutWidth = Self.maxTextWidth
        let text = label.fittingSize
        return NSSize(
            width: max(Self.minSize.width, ceil(text.width) + 40),
            height: max(Self.minSize.height, ceil(text.height) + 28))
    }

    private func makeWindow() -> NSPanel {
        let window = NSPanel(
            contentRect: NSRect(origin: .zero, size: Self.minSize),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.hidesOnDeactivate = false
        window.ignoresMouseEvents = true
        window.level = .floating
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        window.backgroundColor = .clear
        window.isOpaque = false
        window.hasShadow = true

        let background = NSVisualEffectView(frame: window.contentLayoutRect)
        background.material = .hudWindow
        background.blendingMode = .behindWindow
        background.state = .active
        background.wantsLayer = true
        background.layer?.cornerRadius = 12
        background.layer?.masksToBounds = true
        background.autoresizingMask = [.width, .height]
        let label = NSTextField(wrappingLabelWithString: String(localized: "Copied"))
        label.font = .systemFont(ofSize: 17, weight: .semibold)
        label.alignment = .center
        label.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(label)
        NSLayoutConstraint.activate([
            label.centerXAnchor.constraint(equalTo: background.centerXAnchor),
            label.centerYAnchor.constraint(equalTo: background.centerYAnchor),
            label.widthAnchor.constraint(lessThanOrEqualToConstant: Self.maxTextWidth),
        ])
        window.contentView = background
        self.label = label
        return window
    }
}
