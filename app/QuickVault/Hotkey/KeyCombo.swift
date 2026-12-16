import AppKit

/// A key with modifiers: the global shortcut that opens the panel.
///
/// Task 5 needs only the stored value (for `Settings`) and the menu's key equivalent.
/// Task 6 adds `displayString`, validation and the Carbon registration.
struct KeyCombo: Codable, Equatable, Sendable {
    /// A virtual key code (`kVK_*` of Carbon `Events.h`).
    var keyCode: UInt32
    var modifiers: NSEvent.ModifierFlags

    init(keyCode: UInt32, modifiers: NSEvent.ModifierFlags) {
        self.keyCode = keyCode
        self.modifiers = modifiers.intersection(.deviceIndependentFlagsMask)
    }

    /// `kVK_Space` (Carbon `Events.h`).
    static let spaceKeyCode: UInt32 = 49

    /// Cmd+Shift+Space (plan, Global Constraints).
    static let defaultCombo = KeyCombo(keyCode: spaceKeyCode, modifiers: [.command, .shift])

    /// The key equivalent of a menu item that shows this combo, or `nil` for a key that
    /// this table does not know (the menu then shows no shortcut).
    var menuKeyEquivalent: String? {
        switch keyCode {
        case Self.spaceKeyCode: " "
        default: nil
        }
    }

    // `NSEvent.ModifierFlags` is not `Codable`: store its raw value.
    private enum CodingKeys: String, CodingKey {
        case keyCode
        case modifiers
    }

    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            keyCode: try container.decode(UInt32.self, forKey: .keyCode),
            modifiers: NSEvent.ModifierFlags(rawValue: try container.decode(UInt.self, forKey: .modifiers))
        )
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(keyCode, forKey: .keyCode)
        try container.encode(modifiers.rawValue, forKey: .modifiers)
    }
}
