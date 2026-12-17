import CoreGraphics

extension SearchModel {
    /// The height of the panel for the current state (spec 7.2): only the bar for an empty
    /// query without suggestions, the bar and the rows for a search, fixed heights for the
    /// detail, the shortcut list and the other states.
    var preferredHeight: CGFloat {
        guard let body = bodyHeight else { return SearchPanel.barHeight }
        // The bar, the divider under it and the body.
        return SearchPanel.barHeight + 1 + body
    }

    private var bodyHeight: CGFloat? {
        if unlock != nil { return SearchPanel.unlockHeight }
        switch state {
        case .noAccounts:
            return SearchPanel.stateHeight
        case .allLocked(let accounts):
            // Without the unlock screen (no `makeUnlockModel`): one row for each account.
            return listHeight(rows: accounts.count, header: false)
        case .ready:
            if overlay == .shortcuts { return SearchPanel.shortcutsHeight }
            if isDetailOpen { return SearchPanel.detailHeight }
            if rows.isEmpty { return query.isEmpty ? nil : SearchPanel.noResultsHeight }
            let list = listHeight(rows: rows.count, header: query.isEmpty)
            guard overlay == .actions else { return list }
            let menu = CGFloat(actions.count) * SearchPanel.menuRowHeight + SearchPanel.listPadding * 2
            return max(list, menu)
        }
    }

    private func listHeight(rows: Int, header: Bool) -> CGFloat {
        let visible = CGFloat(min(rows, SearchPanel.maxVisibleRows))
        return (header ? SearchPanel.sectionHeaderHeight : 0) + visible * SearchPanel.rowHeight
            + SearchPanel.listPadding
    }
}
