import Foundation
@testable import QuickVault

/// A `FillDriving` for the tests: settable results, and every call recorded in order.
/// It records the typed text: the tests use test values only.
@MainActor
final class FakeFillDriver: FillDriving {
    enum Call: Equatable {
        case focused
        case setValue(String)
        case type(String)
        case press(FillKey)
        case secureFocus
    }

    /// What `waitForSecureFocus(pid:)` returns: the Tab reached a password field.
    var secureAfterTab = true

    /// What `focusedField(pid:browser:)` returns.
    var focused: FocusedField = .text
    /// The browser kinds `focusedField(pid:browser:)` was asked with.
    private(set) var focusBrowsers: [Browser?] = []
    /// The number of `modifiersHeld` reads that return true before the keys are released.
    var modifiersHeldReads = 0
    /// When true, `modifiersHeld` is always true (the keys are never released).
    var modifiersAlwaysHeld = false
    /// The number of `modifiersHeld` reads.
    private(set) var modifierReads = 0
    /// What `setFocusedValue(_:pid:)` returns.
    var setValueResult = false
    /// True when secure keyboard entry is on.
    var secureInputOn = false
    /// The pid of the app that turned secure keyboard entry on. `nil`: not known.
    var secureInputOwner: pid_t?
    /// When true, `type(_:)` throws `.typingFailed` (after it records the call).
    var failOnType = false
    private(set) var calls: [Call] = []
    /// The pids the driver was asked about.
    private(set) var pids: [pid_t] = []

    init() {}

    func focusedField(pid: pid_t, browser: Browser?) -> FocusedField {
        calls.append(.focused)
        pids.append(pid)
        focusBrowsers.append(browser)
        return focused
    }

    func setFocusedValue(_ text: String, pid: pid_t) -> Bool {
        calls.append(.setValue(text))
        pids.append(pid)
        return setValueResult
    }

    func type(_ text: String) throws(FillError) {
        calls.append(.type(text))
        if failOnType { throw .typingFailed }
    }

    func secureInputBlocks(pid: pid_t) -> Bool {
        secureInputOn && secureInputOwner != pid
    }

    func press(_ key: FillKey) throws(FillError) {
        calls.append(.press(key))
    }

    func waitForSecureFocus(pid: pid_t) -> Bool {
        calls.append(.secureFocus)
        return secureAfterTab
    }

    var modifiersHeld: Bool {
        modifierReads += 1
        if modifiersAlwaysHeld { return true }
        guard modifiersHeldReads > 0 else { return false }
        modifiersHeldReads -= 1
        return true
    }

    /// True when the driver sent at least one key or text to the app.
    var sentAnything: Bool {
        calls.contains { call in
            switch call {
            case .focused, .secureFocus: false
            case .setValue, .type, .press: true
            }
        }
    }
}
