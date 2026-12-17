import SwiftUI

/// The ⌘/ shortcut list (Plan 6): every key of the panel in two columns. Esc or typing
/// closes it.
struct ShortcutSheetView: View {
    private let columns = [
        GridItem(.flexible(), spacing: Theme.Space.xxl, alignment: .leading),
        GridItem(.flexible(), spacing: Theme.Space.xxl, alignment: .leading),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            Text(String(localized: "Keyboard shortcuts"))
                .font(.system(size: 11, weight: .semibold))
                .textCase(.uppercase)
                .tracking(0.4)
                .foregroundStyle(Theme.brand)
                .accessibilityAddTraits(.isHeader)
            LazyVGrid(columns: columns, alignment: .leading, spacing: Theme.Space.s) {
                ForEach(SearchModel.shortcutEntries) { entry in
                    HStack {
                        Text(entry.title)
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.textPrimary)
                            .lineLimit(1)
                        Spacer(minLength: Theme.Space.s)
                        KeyCap(keys: entry.keys)
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(entry.title)
                    .accessibilityValue(entry.keys)
                }
            }
        }
        .padding(.horizontal, Theme.Space.xxl)
        .padding(.vertical, Theme.Space.l)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Keyboard shortcuts"))
    }
}
