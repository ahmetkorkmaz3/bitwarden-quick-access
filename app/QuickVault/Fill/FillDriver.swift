import ApplicationServices
import Carbon
import Foundation
import IOKit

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
    /// Waits a short time for the focus of `pid` to be a password field (after a Tab).
    /// False when it does not become one.
    func waitForSecureFocus(pid: pid_t) -> Bool
    /// True when secure keyboard entry is on and an app other than `pid` turned it on:
    /// typed keys would not arrive. A browser turns it on itself in a password field,
    /// and keys still reach that browser. An unknown owner blocks.
    func secureInputBlocks(pid: pid_t) -> Bool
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
    /// The longest wait for Chromium's web tree after the request, in microseconds.
    private static let webTreeWait: useconds_t = 400_000
    /// The longest wait for the focus to reach a password field after a Tab, in microseconds.
    private static let secureFocusWait: useconds_t = 500_000
    /// The pause between two reads of the focus while the tree is built, in microseconds.
    private static let webTreePoll: useconds_t = 25_000

    private static let tabKey: CGKeyCode = 48
    private static let returnKey: CGKeyCode = 36

    init() {}

    func focusedField(pid: pid_t, browser: Browser?) -> FocusedField {
        var element = focusedElement(pid: pid)
        if browser == .chromium {
            // Chrome, Edge, Brave and Arc build the web page's tree only for an assistive
            // client: before it, the app has no focused element. The tree is built after the
            // request, so wait for it a short time.
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, Self.axTimeout)
            SystemContextReader.enableWebTree(app)
            var waited: useconds_t = 0
            while !Self.isTextRole(element), waited < Self.webTreeWait {
                usleep(Self.webTreePoll)
                waited += Self.webTreePoll
                element = focusedElement(pid: pid)
            }
        }
        guard let element else { return .unknown }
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

    func secureInputBlocks(pid: pid_t) -> Bool {
        guard IsSecureEventInputEnabled() else { return false }
        let owner = Self.secureInputOwner()
        guard let owner else { return true }
        // A browser helper process (a child of the browser) can own it too.
        return owner != pid && Self.parentPID(of: owner) != pid
    }

    var modifiersHeld: Bool {
        !CGEventSource.flagsState(.combinedSessionState).intersection(Self.modifierFlags).isEmpty
    }

    // MARK: - Helpers

    /// The parent pid of the process `pid`. `nil` when the system does not give it.
    nonisolated static func parentPID(of pid: pid_t) -> pid_t? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&name, 4, &info, &size, nil, 0) == 0, size > 0 else { return nil }
        return info.kp_eproc.e_ppid
    }

    /// The pid of the app that turned secure keyboard entry on in this user's session.
    /// The window server shows it in the registry entry `IOConsoleUsers`. `nil`: not known.
    nonisolated static func secureInputOwner() -> pid_t? {
        let root = IORegistryGetRootEntry(kIOMainPortDefault)
        guard root != 0 else { return nil }
        defer { IOObjectRelease(root) }
        guard let value = IORegistryEntryCreateCFProperty(
            root, "IOConsoleUsers" as CFString, kCFAllocatorDefault, 0
        )?.takeRetainedValue(), let users = value as? [[String: Any]] else { return nil }
        let uid = Int(getuid())
        for user in users where (user["kCGSSessionUserIDKey"] as? Int) == uid {
            if let owner = user["kCGSSessionSecureInputPID"] as? Int { return pid_t(owner) }
        }
        return nil
    }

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

    func waitForSecureFocus(pid: pid_t) -> Bool {
        // The Tab is posted asynchronously: the app moves the focus a little later.
        var waited: useconds_t = 0
        while true {
            if let element = focusedElement(pid: pid),
               stringAttribute(element, kAXSubroleAttribute) == "AXSecureTextField" {
                return true
            }
            guard waited < Self.secureFocusWait else { return false }
            usleep(Self.webTreePoll)
            waited += Self.webTreePoll
        }
    }

    /// True when `element` is a field the fill knows: a secure field or a text field.
    private static func isTextRole(_ element: AXUIElement?) -> Bool {
        guard let element else { return false }
        var role: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role) == .success,
              let role = role as? String
        else { return false }
        return ["AXTextField", "AXTextArea", "AXComboBox", "AXSecureTextField"].contains(role)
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
