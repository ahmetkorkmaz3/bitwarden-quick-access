import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

@MainActor
final class ThemeTests: XCTestCase {
    private func color(_ name: String, _ appearance: NSAppearance.Name) -> NSColor? {
        var result: NSColor?
        NSAppearance(named: appearance)!.performAsCurrentDrawingAppearance {
            result = NSColor(named: name)?.usingColorSpace(.sRGB)
        }
        return result
    }

    func testEveryThemeColorLoadsInLightAndDark() {
        for name in Theme.assetNames {
            for appearance in [NSAppearance.Name.aqua, .darkAqua] {
                XCTAssertNotNil(color(name, appearance), "\(name) \(appearance.rawValue)")
            }
        }
    }

    func testBrandColorMatchesSpec() throws {
        let light = try XCTUnwrap(color("Brand", .aqua))
        XCTAssertEqual(light.redComponent * 255, 0x17, accuracy: 1)
        XCTAssertEqual(light.greenComponent * 255, 0x5D, accuracy: 1)
        XCTAssertEqual(light.blueComponent * 255, 0xDC, accuracy: 1)
    }

    func testWhiteTextOnBrandFillMeetsAA() throws {
        // The selected row and the main button: white text on `BrandFill` in both modes.
        let fill = try XCTUnwrap(NSColor(named: "BrandFill"))
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            XCTAssertGreaterThanOrEqual(
                Theme.contrastRatio(.white, fill, appearance: appearance), 4.5, appearance.rawValue)
        }
    }

    func testSecondaryTextOnSurfaceMeetsAA() throws {
        let text = try XCTUnwrap(NSColor(named: "TextSecondary"))
        let surface = try XCTUnwrap(NSColor(named: "Surface"))
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            XCTAssertGreaterThanOrEqual(
                Theme.contrastRatio(text, surface, appearance: appearance), 4.5, appearance.rawValue)
        }
    }

    func testStatusIconsAreTemplates() throws {
        for name in [StatusItemController.unlockedIcon, StatusItemController.lockedIcon] {
            let image = try XCTUnwrap(NSImage(named: name), name)
            XCTAssertTrue(image.isTemplate, name)
        }
    }

    func testAppIconIsInBundle() {
        XCTAssertEqual(Bundle.main.object(forInfoDictionaryKey: "CFBundleIconName") as? String, "AppIcon")
        XCTAssertNotNil(NSImage(named: "AppIcon"))
    }

    func testKindTintsAreDistinct() {
        let kinds: [ItemKind] = [.login, .card, .secureNote, .identity, .sshKey, .other]
        XCTAssertEqual(Set(kinds.map(\.tintAssetName)).count, kinds.count)
        for kind in kinds { XCTAssertTrue(Theme.assetNames.contains(kind.tintAssetName)) }
    }
}
