import ApplicationServices
import Carbon
import Foundation

/// Reads the focused field of another app and sends text and keys to it.
@MainActor
protocol FillDriving {
    /// The kind of the field that has the focus in the app with `pid`. `browser` is the
    /// target's browser kind: a Chromium browser is first told to build its web content
    /// accessibility tree.
    func focusedField(pid: pid_t, browser: Browser?) -> FocusedField
    /// Sets the value of the focused field with Accessibility. False when that fails.
    /// On false the field keeps its old value: a caller can then type the text without
    /// a double entry. The system driver reads the old value first, and when the app
    /// does not take the new value, it writes the old value back before it returns false.
    func setFocusedValue(_ text: String, pid: pid_t) -> Bool
    /// Types `text` into the front app.
    func type(_ text: String) throws(FillError)
    /// Presses `key` in the front app.
    func press(_ key: FillKey) throws(FillError)
    /// True when secure keyboard entry is on: typed keys would not arrive.
    var secureInputOn: Bool { get }
    /// True while Command, Option, Control or Shift is down. A fill waits until it is false:
    /// the system could apply a held key to the typed text (⌘W, ⌘Tab).
    var modifiersHeld: Bool { get }
}

/// The `FillDriving` of the app: Accessibility and `CGEvent`.
/// It does not keep or log the text it types.
@MainActor
final class SystemFillDriver: FillDriving {
    /// The most UTF-16 units one key event carries.
    private static let chunkLength = 20
    /// The pause between two chunks, in microseconds.
    private static let chunkPause: useconds_t = 3_000
    /// The longest wait for an answer from the target app, in seconds.
    private static let axTimeout: Float = 0.5

    /// The modifier keys that must be up before a fill types.
    private static let modifierFlags: CGEventFlags = [
        .maskCommand, .maskAlternate, .maskControl, .maskShift,
    ]
    /// The Chromium attribute that turns on the web content accessibility tree for a client
    /// that is not a screen reader.
    private static let manualAccessibility = "AXManualAccessibility"

    private static let tabKey: CGKeyCode = 48
    private static let returnKey: CGKeyCode = 36

    init() {}

    func focusedField(pid: pid_t, browser: Browser?) -> FocusedField {
        if browser == .chromium {
            // Chrome, Edge, Brave and Arc build the web page's tree only for an assistive
            // client. Without it the focus reads as the web area (`.unknown`). Other apps
            // refuse the attribute: the result does not matter.
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, Self.axTimeout)
            _ = AXUIElementSetAttributeValue(
                app, Self.manualAccessibility as CFString, kCFBooleanTrue)
        }
        guard let element = focusedElement(pid: pid) else { return .unknown }
        if stringAttribute(element, kAXSubroleAttribute) == "AXSecureTextField" { return .secure }
        switch stringAttribute(element, kAXRoleAttribute) {
        case "AXTextField", "AXTextArea", "AXComboBox":
            return .text
        default:
            return .unknown
        }
    }

    func setFocusedValue(_ text: String, pid: pid_t) -> Bool {
        guard let element = focusedElement(pid: pid) else { return false }
        let secure = stringAttribute(element, kAXSubroleAttribute) == "AXSecureTextField"
        // A field that is not secure must give its old value, so that a value the app
        // changes in the wrong way can be put back. Without it, the text is typed instead.
        let oldValue = secure ? nil : stringAttribute(element, kAXValueAttribute)
        guard secure || oldValue != nil else { return false }
        guard setValue(text, on: element) else { return false }
        // A password field does not return its value: `.success` is the only answer.
        if secure { return true }
        // Other fields must return what was set: some apps answer `.success` and keep
        // another value. The old value goes back before the caller types the text.
        if stringAttribute(element, kAXValueAttribute) == text { return true }
        if let oldValue { _ = setValue(oldValue, on: element) }
        return false
    }

    func type(_ text: String) throws(FillError) {
        // A private state: the keys the user still holds do not seed the events' flags.
        guard let source = CGEventSource(stateID: .privateState) else { throw .typingFailed }
        let chunks = Self.chunks(of: text)
        for (index, chunk) in chunks.enumerated() {
            // This blocks the main actor for 3 ms a chunk: small for a login value.
            if index > 0 { usleep(Self.chunkPause) }
            for keyDown in [true, false] {
                // Virtual key 0 with a Unicode string: the string is typed as is,
                // whatever the keyboard layout (a Turkish layout too).
                guard let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: keyDown) else {
                    throw .typingFailed
                }
                // A modifier still held from the shortcut must not turn text into commands.
                event.flags = []
                chunk.withUnsafeBufferPointer { buffer in
                    event.keyboardSetUnicodeString(stringLength: buffer.count, unicodeString: buffer.baseAddress)
                }
                event.post(tap: .cghidEventTap)
            }
        }
    }

    func press(_ key: FillKey) throws(FillError) {
        guard let source = CGEventSource(stateID: .privateState) else { throw .typingFailed }
        let code = switch key {
        case .tab: Self.tabKey
        case .returnKey: Self.returnKey
        }
        for keyDown in [true, false] {
            guard let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: keyDown) else {
                throw .typingFailed
            }
            event.flags = []
            event.post(tap: .cghidEventTap)
        }
    }

    var secureInputOn: Bool {
        IsSecureEventInputEnabled()
    }

    var modifiersHeld: Bool {
        !CGEventSource.flagsState(.combinedSessionState).intersection(Self.modifierFlags).isEmpty
    }

    // MARK: - Helpers

    /// `text` as UTF-16 chunks of at most `chunkLength` units. A chunk ends only between
    /// Unicode scalars, so a surrogate pair is never split.
    private static func chunks(of text: String) -> [[UniChar]] {
        var chunks: [[UniChar]] = []
        var current: [UniChar] = []
        for scalar in text.unicodeScalars {
            let units = Array(String(scalar).utf16)
            if current.count + units.count > chunkLength {
                chunks.append(current)
                current = []
            }
            current.append(contentsOf: units)
        }
        if !current.isEmpty { chunks.append(current) }
        return chunks
    }

    private func focusedElement(pid: pid_t) -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, Self.axTimeout)
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXUIElementGetTypeID()
        else { return nil }
        let element = unsafeDowncast(value, to: AXUIElement.self)
        AXUIElementSetMessagingTimeout(element, Self.axTimeout)
        return element
    }

    private func setValue(_ text: String, on element: AXUIElement) -> Bool {
        AXUIElementSetAttributeValue(element, kAXValueAttribute as CFString, text as CFString) == .success
    }

    private func stringAttribute(_ element: AXUIElement, _ attribute: String) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success else { return nil }
        return value as? String
    }
}
