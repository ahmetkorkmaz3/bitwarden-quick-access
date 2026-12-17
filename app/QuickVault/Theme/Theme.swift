import AppKit
import QuickVaultCore
import SwiftUI

/// The colors, sizes and shared styles of every QuickVault window. The colors live in
/// `Assets.xcassets`, each with a light and a dark value.
enum Theme {
    /// The accent: icons, links, section titles, focus rings.
    static let brand = Color("Brand")
    /// The fill under white text: the selected row and the main button. Darker than
    /// `brand` in dark mode, so white text keeps a 4.5:1 contrast.
    static let brandFill = Color("BrandFill")
    static let brandDeep = Color("BrandDeep")
    static let brandSoft = Color("BrandSoft")
    static let surface = Color("Surface")
    static let surfaceRaised = Color("SurfaceRaised")
    static let border = Color("Border")
    static let textPrimary = Color("TextPrimary")
    static let textSecondary = Color("TextSecondary")
    static let success = Color("Success")
    static let warning = Color("Warning")
    static let danger = Color("Danger")

    /// Every color asset of the theme.
    static let assetNames = [
        "Brand", "BrandFill", "BrandDeep", "BrandSoft", "Surface", "SurfaceRaised", "Border",
        "TextPrimary", "TextSecondary", "Success", "Warning", "Danger", "KindIdentity",
        "KindSSH", "KindOther", "AccentColor",
    ]

    enum Radius {
        static let panel: CGFloat = 14
        static let card: CGFloat = 8
        static let button: CGFloat = 7
    }

    enum Space {
        static let xs: CGFloat = 4
        static let s: CGFloat = 6
        static let m: CGFloat = 8
        static let ml: CGFloat = 10
        static let l: CGFloat = 12
        static let xl: CGFloat = 16
        static let xxl: CGFloat = 20
        static let xxxl: CGFloat = 24
    }

    /// The WCAG contrast ratio of two colors (1 to 21) in the given appearance.
    static func contrastRatio(_ first: NSColor, _ second: NSColor, appearance: NSAppearance.Name) -> Double {
        var ratio = 1.0
        NSAppearance(named: appearance)?.performAsCurrentDrawingAppearance {
            let a = luminance(first)
            let b = luminance(second)
            ratio = (max(a, b) + 0.05) / (min(a, b) + 0.05)
        }
        return ratio
    }

    private static func luminance(_ color: NSColor) -> Double {
        guard let rgb = color.usingColorSpace(.sRGB) else { return 0 }
        func channel(_ value: CGFloat) -> Double {
            let v = Double(value)
            return v <= 0.03928 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * channel(rgb.redComponent) + 0.7152 * channel(rgb.greenComponent)
            + 0.0722 * channel(rgb.blueComponent)
    }
}

extension ItemKind {
    /// The color asset under the type icon.
    var tintAssetName: String {
        switch self {
        case .login: "Brand"
        case .card: "Success"
        case .secureNote: "Warning"
        case .identity: "KindIdentity"
        case .sshKey: "KindSSH"
        case .other: "KindOther"
        }
    }

    var tint: Color { Color(tintAssetName) }
}

/// The main button: white text on `brandFill`, rounded corners.
struct PrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.body.weight(.semibold))
            .foregroundStyle(.white)
            .padding(.horizontal, Theme.Space.xl)
            .padding(.vertical, Theme.Space.s)
            .frame(minHeight: 28)
            .background(
                Theme.brandFill.opacity(configuration.isPressed ? 0.8 : 1),
                in: RoundedRectangle(cornerRadius: Theme.Radius.button, style: .continuous))
            .opacity(isEnabled ? 1 : 0.5)
            .contentShape(Rectangle())
    }
}

extension View {
    /// A field card: the raised surface with a border. A selected card has the accent
    /// border and a soft focus ring.
    func cardBackground(selected: Bool = false) -> some View {
        background(
            RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous)
                .fill(selected ? Theme.surface : Theme.surfaceRaised))
            .overlay(
                RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous)
                    .strokeBorder(selected ? Theme.brand : Theme.border, lineWidth: selected ? 1.5 : 1))
            .shadow(color: selected ? Theme.brand.opacity(0.18) : .clear, radius: 3)
    }
}
