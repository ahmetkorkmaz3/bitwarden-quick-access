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
            "com.google.Chrome.beta", "com.google.Chrome.dev", "org.chromium.Chromium",
            "com.operasoftware.Opera", "com.microsoft.edgemac.Beta", "com.microsoft.edgemac.Dev",
            "com.microsoft.edgemac.Canary",
        ] {
            XCTAssertEqual(Browser.kind(bundleId: chromium), .chromium, chromium)
        }
        for firefox in [
            "org.mozilla.firefox", "org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly",
            "app.zen-browser.zen",
        ] {
            XCTAssertEqual(Browser.kind(bundleId: firefox), .firefox, firefox)
        }
        // The map is pure: an app that is not in the list is not a browser here.
        XCTAssertNil(Browser.kind(bundleId: "com.apple.mail"))
        XCTAssertNil(Browser.kind(bundleId: "com.example.unlisted-browser"))
    }

    /// An app that is not in the list but opens `https` URLs is a browser of kind `.other`.
    /// Its page URL is never read (no Apple Events, no Accessibility read).
    @MainActor
    func testUnlistedWebBrowserIsOther() async throws {
        let finder = try XCTUnwrap(
            NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.finder").first)
        let path = try XCTUnwrap(finder.bundleURL?.standardizedFileURL.path)

        let asBrowser = SystemContextReader(frontmostApp: { finder }, webBrowserPaths: { [path] })
        let target = try XCTUnwrap(asBrowser.frontmostTarget())
        XCTAssertEqual(target.browser, .other)
        let url = await asBrowser.pageURL(for: target)
        XCTAssertNil(url)

        let notBrowser = SystemContextReader(frontmostApp: { finder }, webBrowserPaths: { [] })
        XCTAssertNil(notBrowser.frontmostTarget()?.browser)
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

    /// The page of the focused window: its web area's URL first, else its address field.
    /// Nothing else (no other window) is a source.
    func testFocusedPageURL() {
        let page = URL(string: "https://www.adobe.com/login")
        XCTAssertEqual(
            SystemContextReader.focusedPageURL(webArea: page, addressField: "localhost:3000"),
            page, "The web area wins over the address field")
        XCTAssertEqual(
            SystemContextReader.focusedPageURL(webArea: nil, addressField: "adobe.com/login"),
            URL(string: "https://adobe.com/login"))
        XCTAssertNil(
            SystemContextReader.focusedPageURL(webArea: URL(string: "chrome://newtab"), addressField: nil))
        XCTAssertNil(SystemContextReader.focusedPageURL(webArea: nil, addressField: "Search Google or type a URL"))
        XCTAssertNil(SystemContextReader.focusedPageURL(webArea: nil, addressField: nil))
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
