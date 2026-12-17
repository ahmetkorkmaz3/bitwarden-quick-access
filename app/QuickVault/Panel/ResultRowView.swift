import QuickVaultCore
import SwiftUI

/// One search result (Plan 6): the colored type icon, the name, the subtitle, the account
/// (when more than one account is added), the "Suggested" tag and the TOTP and reprompt
/// marks. The selected row has the brand fill and shows what Enter does (`hint`). No value
/// of the item shows in a row. VoiceOver reads the name and the subtitle.
struct ResultRowView: View {
    let row: ItemRow
    let showsAccount: Bool
    var showsSuggestedTag = true
    let selected: Bool
    var hint: String?

    private var secondary: Color { selected ? Color.white.opacity(0.82) : Theme.textSecondary }

    var body: some View {
        HStack(spacing: Theme.Space.ml) {
            KindIcon(kind: row.kind, size: 28)
            VStack(alignment: .leading, spacing: 1) {
                Text(row.name)
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(1)
                    .truncationMode(.tail)
                HStack(spacing: Theme.Space.xs) {
                    if let subtitle = row.subtitle, !subtitle.isEmpty {
                        Text(subtitle).lineLimit(1).truncationMode(.middle)
                    }
                    if showsAccount {
                        Text(row.accountLabel)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .padding(.horizontal, 5)
                            .background(selected ? Color.white.opacity(0.18) : Theme.surfaceRaised, in: Capsule())
                    }
                }
                .font(.system(size: 11.5))
                .foregroundStyle(secondary)
            }
            Spacer(minLength: Theme.Space.m)
            if row.contextMatch, showsSuggestedTag {
                Text(String(localized: "Suggested"))
                    .font(.system(size: 10.5, weight: .semibold))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .foregroundStyle(selected ? Color.white : Theme.brand)
                    .background(selected ? Color.white.opacity(0.22) : Theme.brandSoft, in: Capsule())
            }
            if row.hasTotp {
                Image(systemName: "clock")
                    .foregroundStyle(secondary)
                    .help(String(localized: "Has a verification code"))
            }
            if row.reprompt {
                Image(systemName: "lock.shield")
                    .foregroundStyle(secondary)
                    .help(String(localized: "Asks for the master password"))
            }
            if let hint {
                Text(hint)
                    .font(.system(size: 11, weight: .medium))
                    .lineLimit(1)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .overlay(
                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                            .strokeBorder(Color.white.opacity(0.5), lineWidth: 1))
                    .accessibilityHidden(true)
            }
        }
        .foregroundStyle(selected ? Color.white : Theme.textPrimary)
        .padding(.horizontal, Theme.Space.ml)
        .frame(maxHeight: .infinity)
        .background(
            selected ? Theme.brandFill : Color.clear,
            in: RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.name)
        .accessibilityValue(accessibilityValue)
        .accessibilityHint(selected ? (hint ?? "") : "")
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }

    /// The subtitle, then the type, the account and the marks.
    private var accessibilityValue: String {
        var parts: [String] = []
        if let subtitle = row.subtitle, !subtitle.isEmpty { parts.append(subtitle) }
        parts.append(row.kind.localizedName)
        if showsAccount { parts.append(row.accountLabel) }
        if row.contextMatch { parts.append(String(localized: "Suggested")) }
        if row.hasTotp { parts.append(String(localized: "Has a verification code")) }
        if row.reprompt { parts.append(String(localized: "Asks for the master password")) }
        return parts.joined(separator: ", ")
    }
}

/// The type symbol in white on the type's color.
struct KindIcon: View {
    let kind: ItemKind
    let size: CGFloat

    var body: some View {
        Image(systemName: kind.symbolName)
            .font(.system(size: size * 0.46, weight: .semibold))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(kind.tint, in: RoundedRectangle(cornerRadius: size * 0.25, style: .continuous))
            .accessibilityHidden(true)
    }
}

extension ItemKind {
    /// The SF Symbol of the type.
    var symbolName: String {
        switch self {
        case .login: "globe"
        case .secureNote: "note.text"
        case .card: "creditcard"
        case .identity: "person.text.rectangle"
        case .sshKey: "key"
        case .other: "doc"
        }
    }

    var localizedName: String {
        switch self {
        case .login: String(localized: "Login")
        case .secureNote: String(localized: "Secure note")
        case .card: String(localized: "Card")
        case .identity: String(localized: "Identity")
        case .sshKey: String(localized: "SSH key")
        case .other: String(localized: "Item")
        }
    }
}
