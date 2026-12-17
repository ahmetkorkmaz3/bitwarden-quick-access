import AppKit
import Carbon.HIToolbox

/// A key with modifiers: the global shortcut that opens the panel.
///
/// A combo needs at least one of Control, Option, Shift or Command: a key without a
/// modifier is not a valid global shortcut (it would take the key from every app).
struct KeyCombo: Codable, Equatable, Sendable {
    /// A virtual key code (`kVK_*` of Carbon `Events.h`). It names a physical key, not a
    /// character.
    var keyCode: UInt32
    /// Only the modifiers of a shortcut are kept: Control, Option, Shift and Command.
    var modifiers: NSEvent.ModifierFlags

    /// The modifiers a shortcut can use.
    static let shortcutModifiers: NSEvent.ModifierFlags = [.control, .option, .shift, .command]

    init(keyCode: UInt32, modifiers: NSEvent.ModifierFlags) {
        self.keyCode = keyCode
        self.modifiers = modifiers.intersection(Self.shortcutModifiers)
    }

    /// `kVK_Space` (Carbon `Events.h`).
    static let spaceKeyCode = UInt32(kVK_Space)

    /// Cmd+Shift+Space (plan, Global Constraints).
    static let defaultCombo = KeyCombo(keyCode: spaceKeyCode, modifiers: [.command, .shift])

    /// `false` for a combo without a modifier.
    var isValid: Bool { !modifiers.isEmpty }

    /// The combo as the system menus show it, for example `⇧⌘Space`. The symbols come in
    /// the system's order: Control, Option, Shift, Command.
    var displayString: String {
        var text = ""
        if modifiers.contains(.control) { text += "⌃" }
        if modifiers.contains(.option) { text += "⌥" }
        if modifiers.contains(.shift) { text += "⇧" }
        if modifiers.contains(.command) { text += "⌘" }
        return text + keyName
    }

    /// The Carbon modifier mask (`cmdKey`, `shiftKey`, …) for `RegisterEventHotKey`.
    var carbonModifiers: UInt32 {
        var mask = 0
        if modifiers.contains(.control) { mask |= controlKey }
        if modifiers.contains(.option) { mask |= optionKey }
        if modifiers.contains(.shift) { mask |= shiftKey }
        if modifiers.contains(.command) { mask |= cmdKey }
        return UInt32(mask)
    }

    /// The key equivalent of a menu item that shows this combo, or `nil` for a key that
    /// has no character (the menu then shows no shortcut).
    var menuKeyEquivalent: String? {
        if keyCode == Self.spaceKeyCode { return " " }
        if let special = Self.specialKeys[keyCode] { return special.menuKey }
        return Self.character(for: keyCode)?.lowercased()
    }

    // MARK: Key names

    /// The name of the key: a fixed name for the keys without a character, otherwise the
    /// character of the current keyboard layout, in upper case.
    private var keyName: String {
        if let special = Self.specialKeys[keyCode] { return special.name }
        if let character = Self.character(for: keyCode) { return character.uppercased() }
        return String(localized: "Key \(Int(keyCode))", comment: "Key name: a key without a known name")
    }

    private struct SpecialKey {
        let name: String
        let menuKey: String?
    }

    private static func function(_ key: Int) -> String? {
        guard let scalar = Unicode.Scalar(key) else { return nil }
        return String(Character(scalar))
    }

    /// The keys that the layout does not give a printable character for. The names are the
    /// system's symbols. Space and the F keys are words, so they come from
    /// `Localizable.xcstrings`.
    private static let specialKeys: [UInt32: SpecialKey] = {
        var keys: [Int: SpecialKey] = [
            kVK_Space: SpecialKey(name: String(localized: "Space", comment: "Key name"), menuKey: " "),
            kVK_Return: SpecialKey(name: "↩", menuKey: "\r"),
            kVK_ANSI_KeypadEnter: SpecialKey(name: "⌤", menuKey: "\u{3}"),
            kVK_Tab: SpecialKey(name: "⇥", menuKey: "\t"),
            kVK_Delete: SpecialKey(name: "⌫", menuKey: "\u{8}"),
            kVK_ForwardDelete: SpecialKey(name: "⌦", menuKey: function(NSDeleteFunctionKey)),
            kVK_Escape: SpecialKey(name: "⎋", menuKey: "\u{1b}"),
            kVK_LeftArrow: SpecialKey(name: "←", menuKey: function(NSLeftArrowFunctionKey)),
            kVK_RightArrow: SpecialKey(name: "→", menuKey: function(NSRightArrowFunctionKey)),
            kVK_UpArrow: SpecialKey(name: "↑", menuKey: function(NSUpArrowFunctionKey)),
            kVK_DownArrow: SpecialKey(name: "↓", menuKey: function(NSDownArrowFunctionKey)),
            kVK_Home: SpecialKey(name: "↖", menuKey: function(NSHomeFunctionKey)),
            kVK_End: SpecialKey(name: "↘", menuKey: function(NSEndFunctionKey)),
            kVK_PageUp: SpecialKey(name: "⇞", menuKey: function(NSPageUpFunctionKey)),
            kVK_PageDown: SpecialKey(name: "⇟", menuKey: function(NSPageDownFunctionKey)),
        ]
        let functionKeys = [
            kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10,
            kVK_F11, kVK_F12, kVK_F13, kVK_F14, kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19,
            kVK_F20,
        ]
        for (index, code) in functionKeys.enumerated() {
            keys[code] = SpecialKey(
                name: String(localized: "F\(index + 1)", comment: "Key name: function key"),
                menuKey: function(NSF1FunctionKey + index))
        }
        return Dictionary(uniqueKeysWithValues: keys.map { (UInt32($0.key), $0.value) })
    }()

    /// The character the key types without modifiers on the current keyboard layout (a
    /// Turkish Q layout gives `ş` for the ANSI `;` key), or `nil`.
    private static func character(for keyCode: UInt32) -> String? {
        guard let source = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue(),
              let pointer = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData)
        else { return nil }
        let data = Unmanaged<CFData>.fromOpaque(pointer).takeUnretainedValue() as Data
        var deadKeyState: UInt32 = 0
        var length = 0
        var characters = [UniChar](repeating: 0, count: 4)
        let status = data.withUnsafeBytes { bytes -> OSStatus in
            guard let layout = bytes.baseAddress?.assumingMemoryBound(to: UCKeyboardLayout.self) else {
                return OSStatus(paramErr)
            }
            return UCKeyTranslate(
                layout, UInt16(keyCode), UInt16(kUCKeyActionDisplay), 0, UInt32(LMGetKbdType()),
                OptionBits(kUCKeyTranslateNoDeadKeysBit), &deadKeyState, characters.count, &length,
                &characters)
        }
        guard status == noErr, length > 0 else { return nil }
        let text = String(utf16CodeUnits: characters, count: length)
        guard let scalar = text.unicodeScalars.first,
              !CharacterSet.controlCharacters.contains(scalar),
              !CharacterSet.whitespaces.contains(scalar)
        else { return nil }
        return text
    }

    // MARK: Codable

    // `NSEvent.ModifierFlags` is not `Codable`: store its raw value.
    private enum CodingKeys: String, CodingKey {
        case keyCode
        case modifiers
    }

    /// A stored combo without a modifier does not decode, so `Settings.load` falls back to
    /// the default.
    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            keyCode: try container.decode(UInt32.self, forKey: .keyCode),
            modifiers: NSEvent.ModifierFlags(rawValue: try container.decode(UInt.self, forKey: .modifiers))
        )
        guard isValid else {
            throw DecodingError.dataCorruptedError(
                forKey: .modifiers, in: container, debugDescription: "A shortcut needs a modifier.")
        }
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(keyCode, forKey: .keyCode)
        try container.encode(modifiers.rawValue, forKey: .modifiers)
    }
}
