import QuickVaultCore
import SwiftUI

/// The detail of the selected item: its fields in the core's order. A value that is not
/// revealed shows the mask. A password the organization hides reads "Hidden by your
/// organization" and cannot be copied. An item with TOTP shows its one-time code and the
/// seconds left. The panel's short notice shows at the bottom.
struct DetailView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        content
            .overlay(alignment: .bottom) {
                if let notice = model.notice {
                    NoticeView(text: notice, action: model.noticeAction)
                        .padding(10)
                        .transition(.opacity)
                }
            }
    }

    @ViewBuilder
    private var content: some View {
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
                            isMasked: model.displayValue(for: field) == SearchModel.mask,
                            isCopyable: model.isCopyable(field),
                            selected: model.focus == .detail && index == model.selectedField
                        )
                        .contentShape(Rectangle())
                        .onTapGesture { model.selectField(index) }
                    }

                    if detail.row.hasTotp {
                        TotpRowView(display: model.totp)
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "Item details"))
        } else if model.detailLoadFailed {
            Label(String(localized: "This item could not be loaded."), systemImage: "exclamationmark.triangle")
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Text(String(localized: "Select an item to see its details."))
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// The one-time code, in two groups of digits, and the seconds left.
private struct TotpRowView: View {
    let display: TotpDisplay

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(String(localized: "One-time code"))
                .font(.caption)
                .foregroundStyle(.secondary)
            HStack(spacing: 8) {
                Text(codeText)
                    .font(.body.monospaced())
                    .textSelection(.disabled)
                if case .code(let code) = display {
                    Text(String(localized: "\(Int(code.secondsLeft)) seconds left"))
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(code.secondsLeft <= 5 ? Color.red : Color.secondary)
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(String(localized: "One-time code"))
        .accessibilityValue(accessibilityValue)
    }

    private var codeText: String {
        switch display {
        case .code(let code): Self.grouped(code.code)
        case .needsReprompt: SearchModel.mask
        case .none, .unavailable: SearchModel.unavailable
        }
    }

    private var accessibilityValue: String {
        switch display {
        case .code(let code):
            code.code + ", " + String(localized: "\(Int(code.secondsLeft)) seconds left")
        case .needsReprompt: String(localized: "Hidden value")
        case .none, .unavailable: String(localized: "Not available")
        }
    }

    /// "123456" as "123 456", "12345678" as "1234 5678".
    static func grouped(_ code: String) -> String {
        guard code.count >= 6, code.count % 2 == 0 else { return code }
        let half = code.index(code.startIndex, offsetBy: code.count / 2)
        return code[..<half] + " " + code[half...]
    }
}

/// A short message over the bottom of the detail.
private struct NoticeView: View {
    let text: String
    /// A button after the text ("Open System Settings").
    let action: NoticeAction?

    var body: some View {
        HStack(spacing: 8) {
            Text(text)
                .font(.callout)
                .accessibilityAddTraits(.isStaticText)
                .accessibilityLabel(text)
            if let action {
                Button(action.title) { action.perform() }
                    .controlSize(.small)
                    .accessibilityLabel(action.title)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.thickMaterial, in: Capsule())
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
    /// The label in the user's language, by `field`. The core's English `label` is not
    /// used, except for a custom field: its name is user data and stays as given.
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
        case .identityField(let name): name.localizedLabel
        case .uri(let index):
            index == 0 ? String(localized: "Website") : String(localized: "Website \(Int(index) + 1)")
        case .custom: label
        }
    }
}

extension IdentityField {
    var localizedLabel: String {
        switch self {
        case .title: String(localized: "Title")
        case .firstName: String(localized: "First name")
        case .middleName: String(localized: "Middle name")
        case .lastName: String(localized: "Last name")
        case .address1: String(localized: "Address 1")
        case .address2: String(localized: "Address 2")
        case .address3: String(localized: "Address 3")
        case .city: String(localized: "City")
        case .state: String(localized: "State / Province")
        case .postalCode: String(localized: "Postal code")
        case .country: String(localized: "Country")
        case .company: String(localized: "Company")
        case .email: String(localized: "Email")
        case .phone: String(localized: "Phone")
        case .ssn: String(localized: "Social Security number")
        case .username: String(localized: "Username")
        case .passportNumber: String(localized: "Passport number")
        case .licenseNumber: String(localized: "License number")
        }
    }
}
