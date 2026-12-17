import AppKit
import Carbon.HIToolbox

/// The floating search panel. It takes the keyboard without activating the app, so the
/// app the user works in stays frontmost (the fill of Plan 4 types into that app).
@MainActor
final class SearchPanel: NSPanel {
    static let size = NSSize(width: 760, height: 460)
    /// The top edge of the panel is this part of the screen height below the screen's top.
    static let topOffsetFraction: CGFloat = 0.2

    /// How many panels the app made. `PanelController` makes one at launch.
    private(set) static var createdCount = 0

    /// Esc was pressed (and no text input method is composing).
    var onCancel: () -> Void = {}
    /// The panel lost the keyboard (a click in another app or in a window of this app).
    var onResignKey: () -> Void = {}
    /// A shortcut of the panel (`PanelShortcut`). Returns true when it was used.
    var onShortcut: (PanelShortcut) -> Bool = { _ in false }
    /// Runs an edit command in the search field's editor. The tests replace it with a spy,
    /// so they never touch the user's pasteboard.
    var performEdit: (EditCommand, NSTextView) -> Void = { command, editor in
        command.perform(in: editor)
    }

    init() {
        super.init(
            contentRect: NSRect(origin: .zero, size: Self.size),
            styleMask: [.nonactivatingPanel, .fullSizeContentView, .borderless],
            backing: .buffered,
            defer: false)
        Self.createdCount += 1

        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        hidesOnDeactivate = false
        isFloatingPanel = true
        isReleasedWhenClosed = false
        isMovableByWindowBackground = false
        backgroundColor = .clear
        isOpaque = false
        hasShadow = true
        animationBehavior = .utilityWindow
        setAccessibilityLabel(String(localized: "QuickVault search"))
        // ⌘Z in the search field: the shared field editor records its edits.
        (fieldEditor(true, for: nil) as? NSTextView)?.allowsUndo = true
    }

    // A borderless window cannot become key by default.
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    override func resignKey() {
        super.resignKey()
        onResignKey()
    }

    override func cancelOperation(_ sender: Any?) {
        onCancel()
    }

    override func sendEvent(_ event: NSEvent) {
        // Esc hides the panel. The text field would use it for completion, so take it here,
        // unless an input method is composing text (then Esc cancels the composition).
        if event.type == .keyDown, event.keyCode == UInt16(kVK_Escape),
           !((firstResponder as? NSTextInputClient)?.hasMarkedText() ?? false) {
            onCancel()
            return
        }
        // ⌘↩ and ⌥↩ fill. They are taken here: the field editor would otherwise put a line
        // break into the query (⌥↩) or drop the key (⌘↩). Plain ↩ stays with the field
        // (`SearchField`), so an input method can still use it.
        if event.type == .keyDown,
           !((firstResponder as? NSTextInputClient)?.hasMarkedText() ?? false),
           let shortcut = PanelShortcut(
               characters: event.charactersIgnoringModifiers ?? "", modifiers: event.modifierFlags),
           shortcut == .fillAndSubmit || shortcut == .fillTOTP {
            _ = onShortcut(shortcut)
            return
        }
        super.sendEvent(event)
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        // The edit shortcuts of the search field win when they apply. The app has no Edit
        // menu (menu bar app), so they are sent to the field editor here.
        if event.type == .keyDown, let editor = firstResponder as? NSTextView, editor.isFieldEditor,
           performEditShortcut(event, in: editor) {
            return true
        }
        // Then the item shortcuts.
        if event.type == .keyDown,
           let shortcut = PanelShortcut(
               characters: event.charactersIgnoringModifiers ?? "", modifiers: event.modifierFlags),
           onShortcut(shortcut) {
            return true
        }
        return super.performKeyEquivalent(with: event)
    }

    /// ⌘X, ⌘V, ⌘A, ⌘Z and ⇧⌘Z always go to the field editor. ⌘C goes there only when
    /// text is selected; otherwise it is the item's ⌘C.
    private func performEditShortcut(_ event: NSEvent, in editor: NSTextView) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        let key = (event.charactersIgnoringModifiers ?? "").lowercased()
        let command: EditCommand
        switch (key, flags) {
        case ("x", [.command]): command = .cut
        case ("v", [.command]): command = .paste
        case ("a", [.command]): command = .selectAll
        case ("z", [.command]): command = .undo
        case ("z", [.command, .shift]): command = .redo
        case ("c", [.command]) where editor.selectedRange().length > 0: command = .copy
        default: return false
        }
        performEdit(command, editor)
        return true
    }

    /// The frame on `screen`: centred horizontally, the top edge 20% of the screen height
    /// below the top of the screen.
    static func frame(on screen: NSScreen) -> NSRect {
        let area = screen.frame
        return NSRect(
            x: (area.midX - size.width / 2).rounded(),
            y: (area.maxY - area.height * topOffsetFraction - size.height).rounded(),
            width: size.width,
            height: size.height)
    }
}

/// A standard edit command of the search field (the app has no Edit menu).
enum EditCommand: Equatable {
    case cut, copy, paste, selectAll, undo, redo

    @MainActor
    func perform(in editor: NSTextView) {
        switch self {
        case .cut: editor.cut(nil)
        case .copy: editor.copy(nil)
        case .paste: editor.paste(nil)
        case .selectAll: editor.selectAll(nil)
        case .undo: editor.undoManager?.undo()
        case .redo: editor.undoManager?.redo()
        }
    }
}
