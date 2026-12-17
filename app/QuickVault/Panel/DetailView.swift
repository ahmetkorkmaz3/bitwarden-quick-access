import QuickVaultCore
import SwiftUI

/// The detail of the selected item (Plan 6). It opens in place of the list with ⌘I, →,
/// a double click or the menu, and Esc or ← closes it. The fields show as cards in the
/// core's order. A value that is not revealed shows the mask. A password the organization
/// hides reads "Hidden by your organization" and cannot be copied. An item with TOTP shows
/// its one-time code and a ring with the seconds left.
struct DetailView: View {
    @ObservedObject var model: SearchModel

    var body: some View {
        if let detail = model.detail {
            VStack(alignment: .leading, spacing: 0) {
                Button(action: { model.closeDetail() }) {
                    Label(detail.row.name, systemImage: "chevron.left")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Theme.brand)
                        .lineLimit(1)
                }
                .buttonStyle(.plain)
                .padding(.horizontal, Theme.Space.xl)
                .padding(.top, Theme.Space.m)
                .help(String(localized: "Back to the list (Esc)"))
                .accessibilityLabel(String(localized: "Back to the list"))

                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: Theme.Space.s) {
                            header(detail)
                                .padding(.bottom, Theme.Space.s)
                            ForEach(Array(detail.fields.enumerated()), id: \.element.field) { index, field in
                                let value = model.displayValue(for: field)
                                FieldRowView(
                                    label: field.localizedLabel,
                                    value: value,
                                    isMasked: value == SearchModel.mask,
                                    isCopyable: model.isCopyable(field),
                                    selected: index == model.selectedField
                                )
                                .id(index)
                                .contentShape(Rectangle())
                                .onTapGesture { model.selectField(index) }
                            }
                            if detail.row.hasTotp {
                                TotpRowView(display: model.totp)
                            }
                            if detail.fields.isEmpty, !detail.row.hasTotp {
                                Text(String(localized: "This item has no fields."))
                                    .font(.callout)
                                    .foregroundStyle(Theme.textSecondary)
                            }
                        }
                        .padding(.horizontal, Theme.Space.xl)
                        .padding(.vertical, Theme.Space.l)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .onChange(of: model.selectedField) { _, index in proxy.scrollTo(index) }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "Item details"))
        } else if model.detailLoadFailed {
            EmptyStateView(
                symbol: "exclamationmark.triangle",
                title: String(localized: "This item could not be loaded."),
                message: "", compact: true)
        }
    }

    private func header(_ detail: ItemDetail) -> some View {
        HStack(spacing: Theme.Space.l) {
            KindIcon(kind: detail.row.kind, size: 36)
            VStack(alignment: .leading, spacing: 2) {
                Text(detail.row.name)
                    .font(.system(size: 15, weight: .bold))
                    .foregroundStyle(Theme.textPrimary)
                    .lineLimit(2)
                let parts = [detail.row.subtitle, model.showsAccountLabel ? detail.row.accountLabel : nil]
                    .compactMap { $0 }.filter { !$0.isEmpty }
                if !parts.isEmpty {
                    Text(parts.joined(separator: " · "))
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.textSecondary)
                        .lineLimit(1)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// The one-time code, in two groups of digits, and a ring with the seconds left.
private struct TotpRowView: View {
    let display: TotpDisplay

    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                FieldLabel(text: String(localized: "One-time code"))
                Text(codeText)
                    .font(.system(size: 15, weight: .semibold, design: .monospaced))
                    .foregroundStyle(Theme.textPrimary)
                    .textSelection(.disabled)
            }
            Spacer()
            if case .code(let code) = display {
                let urgent = code.secondsLeft <= 5
                ZStack {
                    Circle().stroke(Theme.border, lineWidth: 3)
                    Circle()
                        .trim(from: 0, to: min(max(CGFloat(code.secondsLeft) / 30, 0), 1))
                        .stroke(urgent ? Theme.danger : Theme.brand, style: StrokeStyle(lineWidth: 3, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                    Text("\(Int(code.secondsLeft))")
                        .font(.system(size: 9, weight: .semibold).monospacedDigit())
                        .foregroundStyle(urgent ? Theme.danger : Theme.textSecondary)
                }
                .frame(width: 24, height: 24)
            }
        }
        .padding(.horizontal, Theme.Space.ml)
        .padding(.vertical, Theme.Space.s)
        .cardBackground()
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

/// A short message over the bottom of the panel.
struct NoticeView: View {
    let text: String
    /// A button after the text ("Open System Settings").
    let action: NoticeAction?

    var body: some View {
        HStack(spacing: Theme.Space.m) {
            Text(text)
                .font(.callout)
                .foregroundStyle(Theme.textPrimary)
                .accessibilityAddTraits(.isStaticText)
                .accessibilityLabel(text)
            if let action {
                Button(action.title) { action.perform() }
                    .controlSize(.small)
                    .accessibilityLabel(action.title)
            }
        }
        .padding(.horizontal, Theme.Space.l)
        .padding(.vertical, Theme.Space.s)
        .background(Theme.surfaceRaised, in: Capsule())
        .overlay(Capsule().strokeBorder(Theme.border, lineWidth: 1))
        .shadow(color: .black.opacity(0.12), radius: 6, y: 2)
    }
}

/// The small upper-case title of a field card.
struct FieldLabel: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 10.5, weight: .semibold))
            .textCase(.uppercase)
            .tracking(0.3)
            .foregroundStyle(Theme.textSecondary)
    }
}

private struct FieldRowView: View {
    let label: String
    let value: String
    let isMasked: Bool
    let isCopyable: Bool
    let selected: Bool

    var body: some View {
        HStack(alignment: .center, spacing: Theme.Space.m) {
            VStack(alignment: .leading, spacing: 2) {
                FieldLabel(text: label)
                Text(value)
                    .font(isMasked ? .system(size: 13, design: .monospaced) : .system(size: 13))
                    .foregroundStyle(isCopyable ? Theme.textPrimary : Theme.textSecondary)
                    .lineLimit(3)
                    .textSelection(.disabled)
            }
            Spacer(minLength: 0)
            if selected {
                Text(!isCopyable
                    ? String(localized: "Not copyable")
                    : isMasked ? String(localized: "↩ Copy · ⌘R Show") : String(localized: "↩ Copy"))
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(isCopyable ? Theme.brand : Theme.textSecondary)
                    .accessibilityHidden(true)
            }
        }
        .padding(.horizontal, Theme.Space.ml)
        .padding(.vertical, Theme.Space.s)
        .frame(maxWidth: .infinity, alignment: .leading)
        .cardBackground(selected: selected)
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
