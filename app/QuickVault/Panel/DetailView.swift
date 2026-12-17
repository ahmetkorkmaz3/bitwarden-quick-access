import QuickVaultCore
import SwiftUI

/// The detail of the selected item: its fields in the core's order. A value that is not
/// revealed shows the mask. A password the organization hides reads "Hidden by your
/// organization" and cannot be copied.
struct DetailView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        if let detail = model.detail {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(spacing: 10) {
                        Image(systemName: detail.row.kind.symbolName)
                            .font(.title2)
                            .foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(detail.row.name)
                                .font(.headline)
                                .lineLimit(2)
                            if let subtitle = detail.row.subtitle, !subtitle.isEmpty {
                                Text(subtitle)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }
                    }
                    .accessibilityElement(children: .combine)

                    ForEach(Array(detail.fields.enumerated()), id: \.element.field) { index, field in
                        FieldRowView(
                            label: field.localizedLabel,
                            value: model.displayValue(for: field),
                            isMasked: model.revealed[field.field] == nil,
                            isCopyable: model.isCopyable(field),
                            selected: model.focus == .detail && index == model.selectedField
                        )
                        .contentShape(Rectangle())
                        .onTapGesture { model.selectField(index) }
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "Item details"))
        } else {
            Text(String(localized: "Select an item to see its details."))
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

private struct FieldRowView: View {
    let label: String
    let value: String
    let isMasked: Bool
    let isCopyable: Bool
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(.caption)
                .foregroundStyle(.secondary)
            Text(value)
                .font(.body.monospaced())
                .foregroundStyle(isCopyable ? .primary : .secondary)
                .lineLimit(3)
                .textSelection(.disabled)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            selected ? Color.accentColor.opacity(0.2) : Color.clear,
            in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(accessibilityValue)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var accessibilityValue: String {
        // VoiceOver does not read the mask's dots.
        var text = isMasked && isCopyable ? String(localized: "Hidden value") : value
        if !isCopyable { text += ", " + String(localized: "Not copyable") }
        return text
    }
}

extension FieldView {
    /// The label in the user's language. The core gives English labels. A custom field's
    /// label is its name and stays as it is. Identity and URL fields keep the core's label.
    var localizedLabel: String {
        switch field {
        case .username: String(localized: "Username")
        case .password: String(localized: "Password")
        case .totp: String(localized: "Authenticator key")
        case .notes: String(localized: "Notes")
        case .cardNumber: String(localized: "Card number")
        case .cardCode: String(localized: "Security code")
        case .cardExpiry: String(localized: "Expiration")
        case .sshPrivateKey: String(localized: "Private key")
        case .sshPublicKey: String(localized: "Public key")
        case .identityField, .custom, .uri: label
        }
    }
}
