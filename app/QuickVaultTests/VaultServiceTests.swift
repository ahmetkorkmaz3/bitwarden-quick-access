import Foundation
import XCTest
@testable import QuickVault

/// The real Rust vault, on a temporary store. No network.
final class VaultServiceTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appending(path: "QuickVaultTests-\(UUID().uuidString)", directoryHint: .isDirectory)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    @MainActor
    func testNewStoreIsPrivateAndEmpty() throws {
        let store = root.appending(path: "QuickVault/store", directoryHint: .isDirectory)

        let service = try VaultService(rootDirectory: store)

        for url in [root.appending(path: "QuickVault"), store] {
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path(percentEncoded: false))
            let mode = try XCTUnwrap(attributes[.posixPermissions] as? NSNumber).intValue
            XCTAssertEqual(mode & 0o777, 0o700, url.lastPathComponent)
        }
        XCTAssertEqual(service.accounts(), [])
        XCTAssertEqual(service.search(query: "", context: nil, limit: 50), [])
    }

    func testDefaultStoreDirectory() {
        let path = VaultService.defaultStoreDirectory().path(percentEncoded: false)
        XCTAssertTrue(path.hasSuffix("/Library/Application Support/QuickVault/store/"), path)
    }
}
