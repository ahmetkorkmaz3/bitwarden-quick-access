import AppKit
import QuickVaultCore
import SwiftUI

/// The panel content: the search field on top, the result list on the left, the detail of
/// the selected item on the right and the shortcut hints at the bottom.
struct SearchView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass")
                    .font(.title2)
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                SearchField(model: model)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
            Divider()
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            Divider()
            FooterHintsView(hints: model.footerHints)
        }
        .frame(width: SearchPanel.size.width, height: SearchPanel.size.height)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    @ViewBuilder
    private var content: some View {
        switch model.state {
        case .noAccounts:
            StatusRowsView {
                StatusRow(
                    symbol: "person.crop.circle.badge.plus",
                    title: String(localized: "Add an account"),
                    subtitle: String(localized: "Sign in to a Bitwarden account to search it."),
                    selected: true,
                    action: { model.onAddAccountRequested() })
            }
        case .allLocked(let accounts):
            StatusRowsView {
                ForEach(Array(accounts.enumerated()), id: \.element.id) { index, account in
                    StatusRow(
                        symbol: "lock.fill",
                        title: String(localized: "Unlock \(account.email)"),
                        subtitle: account.serverLabel,
                        selected: index == model.selection,
                        action: { model.onUnlockRequested(account) })
                }
            }
        case .ready:
            HStack(spacing: 0) {
                ResultListView(model: model)
                    .frame(width: 300)
                Divider()
                DetailView(model: model)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }
}

/// The result rows, and the "N locked accounts" hint when some accounts are locked.
private struct ResultListView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        VStack(spacing: 0) {
            if model.rows.isEmpty {
                Text(String(localized: "No results"))
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 2) {
                            ForEach(Array(model.rows.enumerated()), id: \.element.item) { index, row in
                                ResultRowView(
                                    row: row,
                                    showsAccount: model.showsAccountLabel,
                                    selected: index == model.selection
                                )
                                .contentShape(Rectangle())
                                .onTapGesture { model.select(index) }
                            }
                        }
                        .padding(6)
                    }
                    .onChange(of: model.selection) { _, index in
                        if model.rows.indices.contains(index) { proxy.scrollTo(model.rows[index].item) }
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(String(localized: "Results"))
            }
            if !model.lockedAccounts.isEmpty {
                Divider()
                Button(action: { model.unlockLockedAccounts() }) {
                    Label(
                        String(localized: "\(model.lockedAccounts.count) locked accounts"),
                        systemImage: "lock")
                        .font(.caption)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .accessibilityHint(String(localized: "Unlock"))
            }
        }
    }
}

/// The rows of the `noAccounts` and `allLocked` states.
private struct StatusRowsView<Rows: View>: View {
    @ViewBuilder let rows: () -> Rows

    var body: some View {
        VStack(spacing: 2) {
            rows()
            Spacer(minLength: 0)
        }
        .padding(6)
    }
}

private struct StatusRow: View {
    let symbol: String
    let title: String
    let subtitle: String
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: symbol)
                    .font(.title3)
                    .frame(width: 24)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).lineLimit(1)
                    Text(subtitle)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(
                selected ? Color.accentColor.opacity(0.25) : Color.clear,
                in: RoundedRectangle(cornerRadius: 6, style: .continuous))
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
/// looks like a plain SwiftUI `TextField` with the `.title2` font.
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
        field.font = .preferredFont(forTextStyle: .title2)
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
                guard model.focus == .list, range.length == 0,
                      range.location == (textView.string as NSString).length,
                      model.detail != nil
                else { return false }
                model.focusDetail()
                return model.focus == .detail
            case #selector(NSResponder.moveLeft(_:)):
                guard model.focus == .detail else { return false }
                model.focusList()
                return true
            default:
                // Esc (`cancelOperation`) is taken by `SearchPanel.sendEvent`.
                return false
            }
        }
    }
}
