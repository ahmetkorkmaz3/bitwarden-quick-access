import AppKit

/// Asks the user to confirm a fill on a site that does not match the login (safety check 2).
@MainActor
protocol FillConfirming {
    /// True when the user chose "Fill". `host` is the page's host, `nil` when the URL could
    /// not be read ("an unknown site").
    func confirm(host: String?) async -> Bool
}

/// The site prompt of a fill. It has the window behavior of the reprompt's password window
/// (`RepromptWindowController`, R11):
/// - a child window of the search panel, so the panel stays while it is open;
/// - a non-activating panel: the user's app stays frontmost;
/// - "Cancel" is the default button (Return), Esc cancels too, and so does a loss of the
///   keyboard;
/// - `onClose` tells the panel why the window closed: `lostKey` false gives the panel the
///   keyboard back, `lostKey` true (another app took it) lets the panel hide;
/// - `cancel()` closes it without a callback (the panel hid, an account locked).
///
/// The host is page data: it is shown, never logged.
@MainActor
final class FillConfirmPrompt: FillConfirming {
    var onClose: (_ lostKey: Bool) -> Void = { _ in }

    private let parent: @MainActor () -> NSWindow?
    private var window: FillConfirmWindow?
    private weak var parentWindow: NSWindow?
    private var continuation: CheckedContinuation<Bool, Never>?

    /// - Parameter parent: the search panel.
    init(parent: @escaping @MainActor () -> NSWindow?) {
        self.parent = parent
    }

    var isOpen: Bool { window != nil }

    /// The title of the prompt for `host`.
    static func title(host: String?) -> String {
        guard let host else { return String(localized: "Fill on an unknown site?") }
        return String(localized: "Fill on \(host)?")
    }

    static var message: String { String(localized: "The site does not match this login.") }

    func confirm(host: String?) async -> Bool {
        cancel()
        return await withCheckedContinuation { continuation in
            self.continuation = continuation
            let window = FillConfirmWindow(title: Self.title(host: host))
            self.window = window
            window.onFill = { [weak self] in self?.finish(confirmed: true, lostKey: false) }
            window.onCancel = { [weak self] in self?.finish(confirmed: false, lostKey: false) }
            window.onLostKey = { [weak self] in self?.finish(confirmed: false, lostKey: true) }
            if let parent = parent() {
                parentWindow = parent
                let frame = parent.frame
                window.setFrameOrigin(NSPoint(
                    x: (frame.midX - window.frame.width / 2).rounded(),
                    y: (frame.midY - window.frame.height / 2).rounded()))
                parent.addChildWindow(window, ordered: .above)
            } else {
                window.center()
            }
            window.present()
        }
    }

    /// Closes the window without a callback: `confirm` returns false.
    func cancel() {
        finish(confirmed: false, lostKey: nil)
    }

    /// `lostKey` nil: no `onClose` call.
    private func finish(confirmed: Bool, lostKey: Bool?) {
        guard let window else { return }
        self.window = nil
        // A dismiss gives the panel the keyboard before the window closes (no moment without
        // a key window). The window's resign-key callback finds `window` nil.
        if lostKey == false { onClose(false) }
        parentWindow?.removeChildWindow(window)
        parentWindow = nil
        window.teardown()
        continuation?.resume(returning: confirmed)
        continuation = nil
        if lostKey == true { onClose(true) }
    }
}

/// The window of `FillConfirmPrompt`.
@MainActor
final class FillConfirmWindow: NSPanel {
    var onFill: () -> Void = {}
    var onCancel: () -> Void = {}
    var onLostKey: () -> Void = {}

    private let fillButton = NSButton()
    private let cancelButton = NSButton()
    private var isTornDown = false

    init(title text: String) {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 360, height: 130),
            styleMask: [.titled, .nonactivatingPanel],
            backing: .buffered, defer: false)
        title = String(localized: "Fill")
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isFloatingPanel = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        setAccessibilityLabel(text)

        let heading = NSTextField(wrappingLabelWithString: text)
        heading.font = .boldSystemFont(ofSize: NSFont.systemFontSize)
        // A long host has no spaces: it breaks anywhere.
        heading.lineBreakMode = .byCharWrapping
        let message = NSTextField(wrappingLabelWithString: FillConfirmPrompt.message)
        message.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        message.textColor = .secondaryLabelColor

        fillButton.title = String(localized: "Fill")
        fillButton.bezelStyle = .push
        fillButton.target = self
        fillButton.action = #selector(fill)
        fillButton.setAccessibilityLabel(String(localized: "Fill"))
        // Cancel is the default button: Return does not fill on a site that does not match.
        cancelButton.title = String(localized: "Cancel")
        cancelButton.bezelStyle = .push
        cancelButton.keyEquivalent = "\r"
        cancelButton.target = self
        cancelButton.action = #selector(cancel)
        cancelButton.setAccessibilityLabel(String(localized: "Cancel"))

        let buttons = NSStackView(views: [fillButton, cancelButton])
        buttons.orientation = .horizontal
        let stack = NSStackView(views: [heading, message, buttons])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 8
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 16, bottom: 16, right: 16)
        stack.translatesAutoresizingMaskIntoConstraints = false
        let content = NSView()
        content.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            stack.topAnchor.constraint(equalTo: content.topAnchor),
            stack.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            heading.widthAnchor.constraint(equalToConstant: 328),
            message.widthAnchor.constraint(equalTo: heading.widthAnchor),
            buttons.trailingAnchor.constraint(equalTo: stack.trailingAnchor, constant: -16),
        ])
        contentView = content
        setContentSize(content.fittingSize)
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    func present() {
        makeKeyAndOrderFront(nil)
        makeFirstResponder(cancelButton)
    }

    override func resignKey() {
        super.resignKey()
        if !isTornDown { onLostKey() }
    }

    override func cancelOperation(_ sender: Any?) {
        cancel()
    }

    @objc private func fill() {
        onFill()
    }

    @objc private func cancel() {
        onCancel()
    }

    /// Closes the window. No callback runs after this.
    func teardown() {
        isTornDown = true
        orderOut(nil)
        close()
    }
}
