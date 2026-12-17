import QuickVaultCore

/// What the panel shows over the list or the detail.
enum PanelOverlay: Equatable {
    case none
    /// The ⌘K action menu of the selected item.
    case actions
    /// The ⌘/ shortcut list.
    case shortcuts
}

/// One entry of the action menu: what it does, its title and its key.
struct PanelAction: Equatable, Identifiable {
    enum Kind: Equatable {
        case fill, fillAndSubmit, fillTOTP
        /// The field Enter copies (`defaultCopyField`).
        case copyDefault
        /// The main secret field (`primaryField`), ⌘C.
        case copyPrimary
        case copyUsername, copyTOTP, showDetails, largeType, openURL
    }

    let kind: Kind
    let title: String
    let keys: String
    var id: Kind { kind }
}

/// One line of the shortcut list.
struct ShortcutEntry: Equatable, Identifiable {
    let keys: String
    let title: String
    var id: String { keys }
}

extension PanelShortcut: CaseIterable {
    static let allCases: [PanelShortcut] = [
        .copyPrimary, .copyUsername, .copyTOTP, .largeType, .openURL, .toggleReveal,
        .fillAndSubmit, .fillTOTP, .showDetails, .actions, .shortcuts, .unlock,
    ]

    /// The keys of the shortcut, as the panel shows them.
    var keys: String {
        switch self {
        case .copyPrimary: "⇧⌘C"
        case .copyUsername: "⌘C"
        case .copyTOTP: "⌥⌘C"
        case .largeType: "⌘L"
        case .openURL: "⌘O"
        case .toggleReveal: "⌘R"
        case .fillAndSubmit: "⌘↩"
        case .fillTOTP: "⌥↩"
        case .showDetails: "⌘I"
        case .actions: "⌘K"
        case .shortcuts: "⌘/"
        case .unlock: "⌘U"
        }
    }
}

extension SearchModel {
    /// The shortcut list (⌘/).
    static let shortcutEntries: [ShortcutEntry] = [
        ShortcutEntry(keys: "↩", title: String(localized: "Fill, copy or show details")),
        ShortcutEntry(keys: "⌘↩", title: String(localized: "Fill and submit")),
        ShortcutEntry(keys: "⌥↩", title: String(localized: "Fill code")),
        ShortcutEntry(keys: "⌘C", title: String(localized: "Copy username or main value")),
        ShortcutEntry(keys: "⇧⌘C", title: String(localized: "Copy password or main value")),
        ShortcutEntry(keys: "⌥⌘C", title: String(localized: "Copy code")),
        ShortcutEntry(keys: "⌘I", title: String(localized: "Show details")),
        ShortcutEntry(keys: "⌘R", title: String(localized: "Show or hide value")),
        ShortcutEntry(keys: "⌘L", title: String(localized: "Show in large type")),
        ShortcutEntry(keys: "⌘O", title: String(localized: "Open website")),
        ShortcutEntry(keys: "⌘K", title: String(localized: "Actions")),
        ShortcutEntry(keys: "⌘/", title: String(localized: "Shortcuts")),
        ShortcutEntry(keys: "⌘U", title: String(localized: "Unlock accounts")),
        ShortcutEntry(keys: "↑↓", title: String(localized: "Move")),
        ShortcutEntry(keys: "esc", title: String(localized: "Back or close")),
    ]

    /// The actions of the selected item, in menu order (spec 7.2). Empty when no item is
    /// selected or the panel is not searching.
    var actions: [PanelAction] {
        guard state == .ready, let row = selectedRow, let detail else { return [] }
        var result: [PanelAction] = []
        if canFill {
            result.append(PanelAction(kind: .fill, title: String(localized: "Fill"), keys: "↩"))
            result.append(PanelAction(
                kind: .fillAndSubmit, title: String(localized: "Fill and submit"), keys: "⌘↩"))
            if row.hasTotp {
                result.append(PanelAction(kind: .fillTOTP, title: String(localized: "Fill code"), keys: "⌥↩"))
            }
        }
        let defaultField = canFill ? nil : defaultCopyField
        if let defaultField {
            result.append(PanelAction(
                kind: .copyDefault, title: Self.copyTitle(defaultField.field), keys: "↩"))
        } else if !canFill {
            result.append(PanelAction(
                kind: .showDetails, title: String(localized: "Show details"), keys: "↩"))
        }
        let username = detail.fields.first(where: { $0.field == .username })
        if let primary = primaryField, isCopyable(primary), primary.field != defaultField?.field {
            // Without a username, ⌘C copies the main field too: the menu shows the shorter key.
            result.append(PanelAction(
                kind: .copyPrimary, title: Self.copyTitle(primary.field),
                keys: username == nil ? "⌘C" : "⇧⌘C"))
        }
        if let username, isCopyable(username),
           defaultField?.field != .username
        {
            result.append(PanelAction(
                kind: .copyUsername, title: String(localized: "Copy username"), keys: "⌘C"))
        }
        if row.hasTotp {
            result.append(PanelAction(kind: .copyTOTP, title: String(localized: "Copy code"), keys: "⌥⌘C"))
        }
        if !result.contains(where: { $0.kind == .showDetails }) {
            result.append(PanelAction(
                kind: .showDetails, title: String(localized: "Show details"), keys: "⌘I"))
        }
        if let primary = primaryField, !isHiddenByOrganization(primary) {
            result.append(PanelAction(
                kind: .largeType, title: String(localized: "Show in large type"), keys: "⌘L"))
        }
        if !detail.uris.isEmpty {
            result.append(PanelAction(kind: .openURL, title: String(localized: "Open website"), keys: "⌘O"))
        }
        return result
    }

    /// The hint on the selected row: what Enter does ("↩ Copy password").
    var rowHint: String? {
        guard let enter = actions.first(where: { $0.keys == "↩" }) else { return nil }
        return "↩ " + enter.title
    }

    private static func copyTitle(_ field: FieldKey) -> String {
        switch field {
        case .password: String(localized: "Copy password")
        case .username: String(localized: "Copy username")
        case .cardNumber: String(localized: "Copy number")
        case .notes: String(localized: "Copy note")
        case .sshPrivateKey: String(localized: "Copy private key")
        default: String(localized: "Copy")
        }
    }

    /// Runs an action of the menu. The menu closes first.
    func performAction(_ kind: PanelAction.Kind) {
        closeOverlay()
        switch kind {
        case .fill: fill(.login)
        case .fillAndSubmit: fill(.loginAndSubmit)
        case .fillTOTP: fill(.totp)
        case .copyDefault: copyDefaultField()
        case .copyPrimary: handle(.copyPrimary)
        case .copyUsername: handle(.copyUsername)
        case .copyTOTP: handle(.copyTOTP)
        case .showDetails: openDetail()
        case .largeType: handle(.largeType)
        case .openURL: handle(.openURL)
        }
    }

    /// Esc: closes the unlock screen over a search, the menu or the shortcut list, then the
    /// detail. False: nothing was open
    /// (the panel closes).
    func handleEscape() -> Bool {
        // The unlock screen over a search (⌘U) closes. With every account locked it is the
        // panel's content: Esc closes the panel.
        if unlock != nil, state == .ready {
            closeUnlock()
            return true
        }
        if overlay != .none {
            closeOverlay()
            return true
        }
        if isDetailOpen {
            closeDetail()
            return true
        }
        return false
    }
}
