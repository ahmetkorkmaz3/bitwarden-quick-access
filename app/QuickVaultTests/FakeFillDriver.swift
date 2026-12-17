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
    }

    /// What `focusedField(pid:)` returns.
    var focused: FocusedField = .text
    /// What `setFocusedValue(_:pid:)` returns.
    var setValueResult = false
    var secureInputOn = false
    /// When true, `type(_:)` throws `.typingFailed` (after it records the call).
    var failOnType = false
    private(set) var calls: [Call] = []
    /// The pids the driver was asked about.
    private(set) var pids: [pid_t] = []

    init() {}

    func focusedField(pid: pid_t) -> FocusedField {
        calls.append(.focused)
        pids.append(pid)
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

    func press(_ key: FillKey) throws(FillError) {
        calls.append(.press(key))
    }

    /// True when the driver sent at least one key or text to the app.
    var sentAnything: Bool {
        calls.contains { call in
            switch call {
            case .focused: false
            case .setValue, .type, .press: true
            }
        }
    }
}
