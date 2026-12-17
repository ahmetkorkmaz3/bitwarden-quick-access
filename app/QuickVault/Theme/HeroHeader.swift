import AppKit
import SwiftUI

/// The blue header of the sign-in and unlock windows: the app icon, a title, a subtitle
/// and, for the password login, a step bar.
struct HeroHeader: View {
    let title: String
    var subtitle: String?
    var step: (current: Int, total: Int)?

    var body: some View {
        VStack(spacing: Theme.Space.s) {
            Image(nsImage: NSApp.applicationIconImage ?? NSImage())
                .resizable()
                .frame(width: 44, height: 44)
                .accessibilityHidden(true)
            Text(title)
                .font(.system(size: 16, weight: .bold))
                .foregroundStyle(.white)
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
            if let subtitle {
                Text(subtitle)
                    .font(.system(size: 12))
                    .foregroundStyle(.white.opacity(0.85))
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            if let step {
                HStack(spacing: Theme.Space.s) {
                    ForEach(1...step.total, id: \.self) { index in
                        Capsule()
                            .fill(.white.opacity(index <= step.current ? 1 : 0.35))
                            .frame(width: 22, height: 4)
                    }
                }
                .padding(.top, 2)
                .accessibilityElement()
                .accessibilityLabel(String(localized: "Step \(step.current) of \(step.total)"))
            }
        }
        .padding(.vertical, Theme.Space.xl)
        .padding(.horizontal, Theme.Space.xxl)
        .frame(maxWidth: .infinity)
        .background(LinearGradient(colors: [Theme.brand, Theme.brandDeep], startPoint: .top, endPoint: .bottom))
    }
}
