import Foundation
import QuickVaultCore

/// What a fill does.
enum FillMode: Equatable, Sendable {
    /// Username and password.
    case login
    /// Username and password, then Return.
    case loginAndSubmit
    /// The current TOTP code only.
    case totp
}

/// The kind of field that has the keyboard focus in the target app.
enum FocusedField: Equatable, Sendable {
    /// A password field: its text is not shown.
    case secure
    /// A plain text field.
    case text
    /// Not known (no Accessibility data, or not a text field).
    case unknown
}

/// A key a fill presses between fields.
enum FillKey: Equatable, Sendable {
    case tab
    case returnKey
}

/// One step of a fill: type a field's value, or press a key.
enum FillStep: Equatable, Sendable {
    case text(FieldKey)
    case key(FillKey)
}

/// Why a fill stopped. Each case has a fixed message in `Localizable.xcstrings`.
/// No case carries a value, a URL or item data.
enum FillError: Error, Equatable, Sendable {
    /// No Accessibility permission.
    case notTrusted
    /// Another app turned secure keyboard entry on: typed keys would not arrive.
    case secureInput
    /// The front app is not the app the panel opened for.
    case targetChanged
    /// No username and the focus is not on a password field.
    case needsPasswordField
    /// The keys could not be sent.
    case typingFailed
    /// A modifier key (Command, Option, Control, Shift) stayed down.
    case modifierHeld
    /// In a browser the focused field could not be read.
    case focusUnknown
    /// The username is typed, but the Tab did not reach a password field (a two-step page):
    /// the password is not typed.
    case usernameOnly

    /// The localized message for the user.
    var message: String {
        switch self {
        case .notTrusted:
            String(localized: "QuickVault needs Accessibility access to fill.")
        case .secureInput:
            String(localized: "Another app blocks typing (secure keyboard entry is on).")
        case .targetChanged:
            String(localized: "Fill stopped: the app changed.")
        case .needsPasswordField:
            String(localized: "Click the password field, then fill again.")
        case .typingFailed:
            String(localized: "QuickVault could not type into the app.")
        case .modifierHeld:
            String(localized: "Release the keys, then fill again.")
        case .focusUnknown:
            String(localized: "Click the field, then fill again.")
        case .usernameOnly:
            String(localized: "Username filled. Go to the password step, then fill again.")
        }
    }
}

/// Turns a fill mode and the focused field into steps. Pure: it sends nothing.
enum FillPlan {
    /// The steps of a fill, or `nil` when nothing may be typed.
    ///
    /// A password goes only into a password field, or after the username and Tab.
    /// Without a username, a field that is not a password field gets nothing: the
    /// password could otherwise land in a field that shows its text.
    static func steps(mode: FillMode, focused: FocusedField, hasUsername: Bool) -> [FillStep]? {
        let submit: [FillStep]
        switch mode {
        case .totp:
            return [.text(.totp)]
        case .login:
            submit = []
        case .loginAndSubmit:
            submit = [.key(.returnKey)]
        }
        switch focused {
        case .secure:
            return [.text(.password)] + submit
        case .text, .unknown:
            guard hasUsername else { return nil }
            return [.text(.username), .key(.tab), .text(.password)] + submit
        }
    }
}

/// Runs the steps of a fill with `driver`.
///
/// Nothing is sent when secure keyboard entry is on or when a value is missing, so a
/// fill never stops half-typed for these reasons. A failed step stops the fill: the
/// later steps do not run. In a native app (`browser == false`) a text step first
/// tries to set the focused field's value with Accessibility, and types it only when
/// that fails. In a browser the value is always typed: web pages do not see a value
/// set through Accessibility.
///
/// Accessibility is used only before the first key step. A key is a `CGEvent` that the
/// app handles later, so a set after a Tab could still reach the previous field (the
/// password would go into the username field). After a key step every text step is
/// typed, so all events stay in one ordered stream.
@MainActor
func runFill(
    steps: [FillStep],
    values: [FieldKey: String],
    pid: pid_t,
    browser: Bool,
    driver: any FillDriving
) throws(FillError) {
    if driver.secureInputBlocks(pid: pid) { throw .secureInput }
    for case .text(let field) in steps where values[field] == nil {
        throw .typingFailed
    }
    var keySent = false
    for step in steps {
        switch step {
        case .text(let field):
            guard let value = values[field] else { throw .typingFailed }
            // Secure input can turn on during a fill: check again before each text.
            if driver.secureInputBlocks(pid: pid) { throw .secureInput }
            // After a Tab the password goes only into a password field. On a two-step page the
            // Tab does not reach one: the password would land in a visible field (spec 4).
            if field == .password, keySent, !driver.waitForSecureFocus(pid: pid) {
                throw .usernameOnly
            }
            if !browser, !keySent, driver.setFocusedValue(value, pid: pid) { continue }
            try driver.type(value)
        case .key(let key):
            try driver.press(key)
            keySent = true
        }
    }
}
