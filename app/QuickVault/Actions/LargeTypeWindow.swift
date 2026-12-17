import AppKit
import Carbon.HIToolbox

/// Shows a value in large type and closes it.
@MainActor
protocol LargeTypePresenting: AnyObject {
    var isOpen: Bool { get }
    func show(_ value: String)
    /// Closes the window without a callback (the panel hides, an account locks).
    func close()
}

/// Owns the large type window. `onClose` tells the panel why the window closed (R11):
/// `lostKey` true when another window or app took the keyboard.
@MainActor
final class LargeTypeController: LargeTypePresenting {
    var onClose: (_ lostKey: Bool) -> Void = { _ in }
    private var window: LargeTypeWindow?

    var isOpen: Bool { window != nil }

    func show(_ value: String) {
        close()
        let window = LargeTypeWindow(value: value)
        window.onDismiss = { [weak self] lostKey in self?.finish(lostKey: lostKey) }
        self.window = window
        window.present()
    }

    func close() {
        guard let window else { return }
        self.window = nil
        window.teardown()
    }

    /// A dismiss gives the panel the keyboard before the window closes (no moment without
    /// a key window). A lost key reports after the close.
    private func finish(lostKey: Bool) {
        guard let window else { return }
        self.window = nil
        // The window's resign-key callback finds `window` nil and does nothing.
        if !lostKey { onClose(false) }
        window.teardown()
        if lostKey { onClose(true) }
    }
}

/// A borderless window above everything, in the middle of the screen. It shows a value in
/// large monospaced type: digits, letters and other characters in different colors, a space
/// after every 4 characters. The space is for display only: the value is not changed.
///
/// Esc, a click or a loss of the keyboard closes it. It is a non-activating panel: it takes
/// the keyboard (Esc) without activating the app. `teardown()` drops the text.
@MainActor
final class LargeTypeWindow: NSPanel {
    /// `true`: the window lost the keyboard. `false`: Esc or a click.
    var onDismiss: (_ lostKey: Bool) -> Void = { _ in }

    static let groupSize = 4
    private static let padding: CGFloat = 32

    private let label = NSTextField(labelWithString: "")
    private var isTornDown = false

    init(value: String) {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 200),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: false)
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isFloatingPanel = true
        level = .screenSaver
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        backgroundColor = .clear
        isOpaque = false
        hasShadow = true
        setAccessibilityLabel(String(localized: "Large type"))

        let screen = NSScreen.main ?? NSScreen.screens.first
        let area = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let maxWidth = (area.width * 0.85).rounded()
        let shown = Self.grouped(value)
        // A monospaced character is about 0.6 em wide. Long values wrap at the smallest size.
        let fitting = maxWidth / (0.6 * CGFloat(max(shown.count, 1)))
        var fontSize = min(max(fitting, 28), 96).rounded()

        label.lineBreakMode = .byCharWrapping
        label.maximumNumberOfLines = 0
        label.preferredMaxLayoutWidth = maxWidth - 2 * Self.padding
        label.setAccessibilityLabel(String(localized: "Large type"))

        let background = NSVisualEffectView()
        background.material = .hudWindow
        background.blendingMode = .behindWindow
        background.state = .active
        background.wantsLayer = true
        background.layer?.cornerRadius = 18
        background.layer?.masksToBounds = true
        label.translatesAutoresizingMaskIntoConstraints = false
        background.addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: background.leadingAnchor, constant: Self.padding),
            label.trailingAnchor.constraint(equalTo: background.trailingAnchor, constant: -Self.padding),
            label.topAnchor.constraint(equalTo: background.topAnchor, constant: Self.padding),
            label.bottomAnchor.constraint(equalTo: background.bottomAnchor, constant: -Self.padding),
        ])
        contentView = background
        // A long value (an SSH key) gets a smaller font until the window fits the screen.
        var size: NSSize
        repeat {
            label.attributedStringValue = Self.attributedText(for: shown, fontSize: fontSize)
            size = background.fittingSize
            fontSize -= 4
        } while size.height > area.height * 0.9 && fontSize >= 12
        setFrame(
            NSRect(
                x: (area.midX - size.width / 2).rounded(), y: (area.midY - size.height / 2).rounded(),
                width: size.width, height: size.height),
            display: false)
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    func present() {
        makeKeyAndOrderFront(nil)
    }

    override func sendEvent(_ event: NSEvent) {
        switch event.type {
        case .keyDown where event.keyCode == UInt16(kVK_Escape):
            onDismiss(false)
        case .leftMouseDown, .rightMouseDown:
            onDismiss(false)
        default:
            super.sendEvent(event)
        }
    }

    override func cancelOperation(_ sender: Any?) {
        onDismiss(false)
    }

    override func resignKey() {
        super.resignKey()
        if !isTornDown { onDismiss(true) }
    }

    /// Closes the window and drops the shown value.
    func teardown() {
        isTornDown = true
        label.attributedStringValue = NSAttributedString()
        orderOut(nil)
        close()
    }

    // MARK: Text

    /// `value` with a space after every `groupSize` characters (grapheme clusters).
    static func grouped(_ value: String) -> String {
        var result = ""
        for (index, character) in value.enumerated() {
            if index > 0, index % groupSize == 0 { result.append(" ") }
            result.append(character)
        }
        return result
    }

    static let digitColor = NSColor(named: "Brand") ?? .systemBlue
    static let letterColor = NSColor.labelColor
    static let symbolColor = NSColor(named: "Warning") ?? .systemOrange

    /// The text in a monospaced font. Digits, letters and other characters have different
    /// colors, so 0 and O or 1 and l differ.
    static func attributedText(for text: String, fontSize: CGFloat) -> NSAttributedString {
        let font = NSFont.monospacedSystemFont(ofSize: fontSize, weight: .medium)
        let result = NSMutableAttributedString()
        for character in text {
            let color: NSColor = if character.isNumber {
                digitColor
            } else if character.isLetter || character.isWhitespace {
                letterColor
            } else {
                symbolColor
            }
            result.append(NSAttributedString(
                string: String(character), attributes: [.font: font, .foregroundColor: color]))
        }
        return result
    }
}
