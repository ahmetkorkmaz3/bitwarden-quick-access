import XCTest
@testable import QuickVault

final class AppUpdaterTests: XCTestCase {
    func testFeedOverrideAcceptsOnlyLoopback() {
        XCTAssertEqual(
            FeedOverride.url(from: "http://127.0.0.1:8000/appcast.xml"),
            URL(string: "http://127.0.0.1:8000/appcast.xml"))
        XCTAssertEqual(
            FeedOverride.url(from: "http://localhost:8000/a.xml"),
            URL(string: "http://localhost:8000/a.xml"))
        XCTAssertNil(FeedOverride.url(from: "https://example.com/appcast.xml"))
        XCTAssertNil(FeedOverride.url(from: "http://127.0.0.1.example.com/a.xml"))
        XCTAssertNil(FeedOverride.url(from: "file:///tmp/a.xml"))
        XCTAssertNil(FeedOverride.url(from: ""))
        XCTAssertNil(FeedOverride.url(from: nil))
    }

    func testFeedOverrideRejectsUserInfoHostTrick() {
        XCTAssertNil(FeedOverride.url(from: "http://localhost@evil.com/a.xml"))
    }

    func testBundledFeedWinsOverSUFeedURLDefault() throws {
        let suite = "org.quickvault.tests.feed.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let bundled = "https://example.test/appcast.xml"
        defaults.set("https://evil.test/a.xml", forKey: "SUFeedURL")

        XCTAssertEqual(FeedResolver.feed(defaults: defaults, bundledFeed: bundled), bundled)

        defaults.set("http://127.0.0.1:8000/a.xml", forKey: FeedOverride.defaultsKey)
        XCTAssertEqual(
            FeedResolver.feed(defaults: defaults, bundledFeed: bundled), "http://127.0.0.1:8000/a.xml")
    }
}
