import AppKit
import XCTest
@testable import QuickVault

final class FillTargetTests: XCTestCase {
    func testBrowserKinds() {
        XCTAssertEqual(Browser.kind(bundleId: "com.apple.Safari"), .safari)
        XCTAssertEqual(Browser.kind(bundleId: "com.apple.SafariTechnologyPreview"), .safari)
        for chromium in [
            "com.google.Chrome", "com.google.Chrome.canary", "com.microsoft.edgemac",
            "com.brave.Browser", "company.thebrowser.Browser", "com.vivaldi.Vivaldi",
        ] {
            XCTAssertEqual(Browser.kind(bundleId: chromium), .chromium, chromium)
        }
        XCTAssertEqual(Browser.kind(bundleId: "org.mozilla.firefox"), .firefox)
        XCTAssertNil(Browser.kind(bundleId: "com.apple.mail"))
    }

    /// Only http and https addresses count. Firefox shows the address without its scheme.
    func testWebURL() {
        XCTAssertEqual(
            SystemContextReader.webURL(from: "https://github.com/login", addsScheme: false),
            URL(string: "https://github.com/login"))
        XCTAssertEqual(
            SystemContextReader.webURL(from: " github.com/login\n", addsScheme: true),
            URL(string: "https://github.com/login"))
        XCTAssertEqual(
            SystemContextReader.webURL(from: "http://example.com", addsScheme: true),
            URL(string: "http://example.com"))
        XCTAssertNil(SystemContextReader.webURL(from: "github.com", addsScheme: false))
        XCTAssertNil(SystemContextReader.webURL(from: "file:///etc/hosts", addsScheme: false))
        XCTAssertNil(SystemContextReader.webURL(from: "about:blank", addsScheme: true))
        XCTAssertNil(SystemContextReader.webURL(from: "", addsScheme: true))
    }

    /// The frontmost app is QuickVault itself: no target.
    @MainActor
    func testOwnAppIsNoTarget() {
        let reader = SystemContextReader(frontmostApp: { NSRunningApplication.current })
        XCTAssertNil(reader.frontmostTarget())
        let none = SystemContextReader(frontmostApp: { nil })
        XCTAssertNil(none.frontmostTarget())
    }
}
