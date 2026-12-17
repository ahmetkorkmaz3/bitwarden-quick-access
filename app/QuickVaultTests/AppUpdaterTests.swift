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
}
