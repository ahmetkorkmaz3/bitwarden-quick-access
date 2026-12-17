import QuickVaultCore

/// The fill keys of the panel (Plan 4): ↩ fills, ⌘↩ fills and submits, ⌥↩ fills the code.
/// The model only passes the request on (`onFill`): `FillController` does the fill and its
/// safety checks.
extension SearchModel {
    /// True when Enter fills: the panel opened over another app (`target`) and the selected
    /// row is a login. Other items, and the panel without a target, copy as in Plan 3.
    var canFill: Bool {
        target != nil && selectedRow?.kind == .login
    }

    /// Asks for a fill of the selected login. False when there is nothing to fill (no target
    /// or not a login).
    @discardableResult
    func fill(_ mode: FillMode) -> Bool {
        guard canFill, let row = selectedRow, let target else { return false }
        onFill(row.item, mode, target)
        return true
    }

    /// The first hints while `canFill`: ↩ (fill from the list, copy from the detail), ⌘↩,
    /// ⌥↩ (only with TOTP: it does nothing without) and ⌘C.
    func fillFooterHints(row: ItemRow) -> [FooterHint] {
        let enter = focus == .detail ? String(localized: "Copy") : String(localized: "Fill")
        var hints = [
            FooterHint(keys: "↩", title: enter),
            FooterHint(keys: "⌘↩", title: String(localized: "Fill and submit")),
        ]
        if row.hasTotp {
            hints.append(FooterHint(keys: "⌥↩", title: String(localized: "Fill code")))
        }
        hints.append(FooterHint(keys: "⌘C", title: String(localized: "Copy password")))
        return hints
    }
}
