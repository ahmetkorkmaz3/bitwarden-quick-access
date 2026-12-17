import SwiftUI

/// The ⌘K action menu of the selected item (Plan 6). ↑↓ move, ↩ runs, Esc closes. A click
/// runs an entry too.
struct ActionMenuView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(model.actions.enumerated()), id: \.element.id) { index, action in
                let selected = index == model.actionSelection
                Button(action: { model.performAction(action.kind) }) {
                    HStack {
                        Text(action.title)
                            .font(.system(size: 13))
                            .lineLimit(1)
                        Spacer(minLength: Theme.Space.l)
                        KeyCap(keys: action.keys, inverted: selected)
                    }
                    .foregroundStyle(selected ? Color.white : Theme.textPrimary)
                    .padding(.horizontal, Theme.Space.ml)
                    .frame(height: SearchPanel.menuRowHeight)
                    .background(
                        selected ? Theme.brandFill : Color.clear,
                        in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(action.title)
                .accessibilityHint(action.keys)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(Theme.Space.xs)
        .frame(width: 260)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Theme.border, lineWidth: 1))
        .shadow(color: .black.opacity(0.18), radius: 12, y: 4)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Actions"))
    }
}

/// A key or a key combination in a small rounded box.
struct KeyCap: View {
    let keys: String
    var inverted = false

    var body: some View {
        Text(keys)
            .font(.system(size: 11, weight: .medium).monospacedDigit())
            .foregroundStyle(inverted ? Color.white : Theme.textSecondary)
            .padding(.horizontal, 5)
            .padding(.vertical, 1)
            .background(
                inverted ? Color.clear : Theme.surfaceRaised,
                in: RoundedRectangle(cornerRadius: 5, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 5, style: .continuous)
                    .strokeBorder(inverted ? Color.white.opacity(0.5) : Theme.border, lineWidth: 1))
    }
}
