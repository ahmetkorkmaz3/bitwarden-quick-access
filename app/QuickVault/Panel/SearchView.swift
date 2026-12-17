import AppKit
import QuickVaultCore
import SwiftUI

/// The panel content (Plan 6): the search bar on top and, under it, the suggestions, the
/// results, the detail, the shortcut list, the unlock screen or an empty state. With an
/// empty query and no suggestion the panel is only the bar.
struct SearchView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        VStack(spacing: 0) {
            SearchBar(model: model)
            if model.preferredHeight > SearchPanel.barHeight {
                Rectangle().fill(Theme.border).frame(height: 1)
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }
        }
        .frame(width: SearchPanel.width, height: model.preferredHeight, alignment: .top)
        .background(Theme.surface)
        .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.Radius.panel, style: .continuous)
                .strokeBorder(Theme.brand.opacity(0.18), lineWidth: 1))
        .overlay(alignment: .bottom) {
            if let notice = model.notice {
                NoticeView(text: notice, action: model.noticeAction)
                    .padding(Theme.Space.ml)
                    .transition(.opacity)
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        if let unlock = model.unlock {
            PanelUnlockView(model: unlock)
        } else {
            switch model.state {
            case .noAccounts:
                EmptyStateView(
                    symbol: "person.crop.circle.badge.plus",
                    title: String(localized: "Add your Bitwarden account"),
                    message: String(localized: "Sign in once. Then search your vault from any app."),
                    buttonTitle: String(localized: "Sign In"),
                    action: { model.onAddAccountRequested() })
            case .allLocked(let accounts):
                // Without the unlock screen (no `makeUnlockModel`): a row for each account.
                VStack(spacing: 2) {
                    ForEach(Array(accounts.enumerated()), id: \.element.id) { index, account in
                        StatusRow(
                            symbol: "lock.fill",
                            title: String(localized: "Unlock \(account.email)"),
                            subtitle: account.serverLabel,
                            selected: index == model.selection,
                            action: { model.onUnlockRequested(account) })
                    }
                }
                .padding(Theme.Space.s)
            case .ready:
                readyContent
            }
        }
    }

    @ViewBuilder
    private var readyContent: some View {
        if model.overlay == .shortcuts {
            ShortcutSheetView()
        } else if model.isDetailOpen {
            DetailView(model: model)
        } else if model.rows.isEmpty {
            if !model.query.isEmpty {
                EmptyStateView(
                    symbol: "magnifyingglass",
                    title: String(localized: "No items match “\(model.query)”"),
                    message: String(localized: "Check the spelling, or search by website or username."),
                    compact: true)
            }
        } else {
            ResultListView(model: model)
                .overlay(alignment: .topTrailing) {
                    if model.overlay == .actions {
                        ActionMenuView(model: model)
                            .padding(Theme.Space.s)
                    }
                }
        }
    }
}

/// The search bar: the search symbol, the field, the locked accounts and the shortcut list
/// button.
private struct SearchBar: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        HStack(spacing: Theme.Space.ml) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(.white)
                .frame(width: 24, height: 24)
                .background(Theme.brandFill, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .accessibilityHidden(true)
            SearchField(model: model)
            if model.state == .ready, !model.lockedAccounts.isEmpty, model.unlock == nil {
                Button(action: { model.showUnlock() }) {
                    Label(
                        String(localized: "\(model.lockedAccounts.count) locked"),
                        systemImage: "lock.fill")
                        .font(.caption.weight(.semibold))
                        .padding(.horizontal, Theme.Space.m)
                        .padding(.vertical, 3)
                        .foregroundStyle(Theme.warning)
                        .background(Theme.warning.opacity(0.14), in: Capsule())
                }
                .buttonStyle(.plain)
                .help(String(localized: "Unlock accounts (⌘U)"))
                .accessibilityLabel(String(localized: "\(model.lockedAccounts.count) locked accounts"))
                .accessibilityHint(String(localized: "Unlock"))
            }
            Button(action: { model.showShortcuts() }) {
                Image(systemName: "questionmark")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundStyle(Theme.textSecondary)
                    .frame(width: 22, height: 22)
                    .overlay(Circle().strokeBorder(Theme.border, lineWidth: 1))
            }
            .buttonStyle(.plain)
            .help(String(localized: "Keyboard shortcuts (⌘/)"))
            .accessibilityLabel(String(localized: "Keyboard shortcuts"))
        }
        .padding(.horizontal, Theme.Space.xl)
        .frame(height: SearchPanel.barHeight)
    }
}

/// The result rows. With an empty query they are the suggestions, under a title.
private struct ResultListView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if model.query.isEmpty {
                        Text(String(localized: "Suggested"))
                            .font(.system(size: 11, weight: .semibold))
                            .textCase(.uppercase)
                            .tracking(0.4)
                            .foregroundStyle(Theme.brand)
                            .padding(.horizontal, Theme.Space.ml)
                            .frame(height: SearchPanel.sectionHeaderHeight, alignment: .bottomLeading)
                            .accessibilityAddTraits(.isHeader)
                    }
                    ForEach(Array(model.rows.enumerated()), id: \.element.item) { index, row in
                        let selected = index == model.selection
                        ResultRowView(
                            row: row,
                            showsAccount: model.showsAccountLabel,
                            showsSuggestedTag: !model.query.isEmpty,
                            selected: selected,
                            hint: selected ? model.rowHint : nil
                        )
                        .frame(height: SearchPanel.rowHeight)
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) {
                            model.select(index)
                            model.openDetail()
                        }
                        .onTapGesture { model.select(index) }
                        .contextMenu {
                            ForEach(model.actions) { action in
                                Button(action.title) {
                                    model.select(index)
                                    model.performAction(action.kind)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, Theme.Space.s)
                .padding(.vertical, SearchPanel.listPadding / 2)
            }
            .scrollIndicators(.automatic)
            .onChange(of: model.selection) { _, index in
                if model.rows.indices.contains(index) { proxy.scrollTo(model.rows[index].item) }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(model.query.isEmpty ? String(localized: "Suggestions") : String(localized: "Results"))
    }
}

/// A row of the locked state without the unlock screen.
private struct StatusRow: View {
    let symbol: String
    let title: String
    let subtitle: String
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: Theme.Space.ml) {
                Image(systemName: symbol)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: 28, height: 28)
                    .background(Theme.warning, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                    Text(subtitle)
                        .font(.system(size: 11.5))
                        .foregroundStyle(selected ? Color.white.opacity(0.85) : Theme.textSecondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .foregroundStyle(selected ? Color.white : Theme.textPrimary)
            .padding(.horizontal, Theme.Space.ml)
            .frame(height: SearchPanel.rowHeight)
            .background(
                selected ? Theme.brandFill : Color.clear,
                in: RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityHint(subtitle)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// The search text field. It is an `NSTextField` so the panel can make it the first
/// responder directly (SwiftUI focus does not reach a field in a non-activating panel). It
/// looks like a plain SwiftUI `TextField` with a 20 pt font.
///
/// The field keeps the keyboard: its delegate takes ↑, ↓, ←, → and Enter and sends them to
/// the model. Esc is taken by `SearchPanel.sendEvent`, the ⌘ shortcuts by
/// `SearchPanel.performKeyEquivalent`.
struct SearchField: NSViewRepresentable {
    @ObservedObject var model: SearchModel

    func makeCoordinator() -> Coordinator { Coordinator(model: model) }

    func makeNSView(context: Context) -> NSTextField {
        let field = NSTextField()
        field.isBordered = false
        field.isBezeled = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = .systemFont(ofSize: 20)
        field.textColor = NSColor(named: "TextPrimary")
        field.placeholderString = String(localized: "Search vault")
        field.setAccessibilityLabel(String(localized: "Search vault"))
        field.cell?.usesSingleLineMode = true
        field.cell?.wraps = false
        field.cell?.isScrollable = true
        field.delegate = context.coordinator
        field.stringValue = model.query
        model.searchField = field
        return field
    }

    func updateNSView(_ field: NSTextField, context: Context) {
        if field.stringValue != model.query { field.stringValue = model.query }
        // Only a search takes text: the field is off on the unlock screen and the other
        // states, so the keyboard goes to their own controls.
        let searching = model.state == .ready && model.unlock == nil
        if field.isEnabled != searching { field.isEnabled = searching }
        let placeholder = if searching {
            String(localized: "Search vault")
        } else if model.state == .noAccounts {
            String(localized: "Add an account to search")
        } else {
            String(localized: "Unlock to search")
        }
        if field.placeholderString != placeholder { field.placeholderString = placeholder }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate {
        private let model: SearchModel

        init(model: SearchModel) { self.model = model }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTextField else { return }
            model.query = field.stringValue
        }

        func control(
            _ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector
        ) -> Bool {
            // An input method that composes text uses these keys itself.
            if textView.hasMarkedText() { return false }
            switch commandSelector {
            case #selector(NSResponder.moveUp(_:)):
                model.moveUp()
                return true
            case #selector(NSResponder.moveDown(_:)):
                model.moveDown()
                return true
            case #selector(NSResponder.insertNewline(_:)):
                model.performDefaultAction()
                return true
            case #selector(NSResponder.moveRight(_:)):
                // → moves to the detail only from the end of the text; else it moves the caret.
                let range = textView.selectedRange()
                guard !model.isDetailOpen, model.overlay == .none, range.length == 0,
                      range.location == (textView.string as NSString).length,
                      model.detail != nil
                else { return false }
                model.openDetail()
                return model.isDetailOpen
            case #selector(NSResponder.moveLeft(_:)):
                guard model.isDetailOpen else { return false }
                model.closeDetail()
                return true
            default:
                // Esc (`cancelOperation`) is taken by `SearchPanel.sendEvent`.
                return false
            }
        }
    }
}
