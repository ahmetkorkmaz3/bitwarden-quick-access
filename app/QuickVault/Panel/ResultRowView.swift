import QuickVaultCore
import SwiftUI

/// One search result: the type symbol, the name, the subtitle, the account (when more than
/// one account is added), the "Suggested" tag (the item matches the front app or page) and
/// the TOTP and reprompt marks. VoiceOver reads the name and the subtitle.
struct ResultRowView: View {
    let row: ItemRow
    let showsAccount: Bool
    let selected: Bool

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: row.kind.symbolName)
                .font(.title3)
                .foregroundStyle(.secondary)
                .frame(width: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                    .lineLimit(1)
                    .truncationMode(.tail)
                HStack(spacing: 4) {
                    if let subtitle = row.subtitle, !subtitle.isEmpty {
                        Text(subtitle).lineLimit(1).truncationMode(.middle)
                    }
                    if showsAccount {
                        Text(row.accountLabel)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .padding(.horizontal, 4)
                            .background(.quaternary, in: Capsule())
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
            if row.contextMatch {
                Text("Suggested")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 1)
                    .background(.quaternary, in: Capsule())
            }
            if row.hasTotp {
                Image(systemName: "clock")
                    .foregroundStyle(.secondary)
                    .help(String(localized: "Has a verification code"))
            }
            if row.reprompt {
                Image(systemName: "lock.shield")
                    .foregroundStyle(.secondary)
                    .help(String(localized: "Asks for the master password"))
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            selected ? Color.accentColor.opacity(0.25) : Color.clear,
            in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.name)
        .accessibilityValue(accessibilityValue)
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
