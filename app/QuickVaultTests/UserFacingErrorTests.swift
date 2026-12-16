import QuickVaultCore
import XCTest
@testable import QuickVault

final class UserFacingErrorTests: XCTestCase {
    func testVaultErrorMapping() {
        XCTAssertEqual(UserFacingError(VaultError.Locked), .locked)
        XCTAssertEqual(UserFacingError(VaultError.RepromptRequired), .repromptRequired)
        XCTAssertEqual(UserFacingError(VaultError.SessionExpired), .sessionExpired)
        XCTAssertEqual(UserFacingError(VaultError.KeyRotated), .keyRotated)
        XCTAssertEqual(UserFacingError(VaultError.Network(message: "x")), .network)
        XCTAssertEqual(UserFacingError(VaultError.Server(status: 500, message: "x")), .server(status: 500))
        XCTAssertEqual(UserFacingError(VaultError.Other(message: "x")), .other)
        XCTAssertEqual(UserFacingError(any: CocoaError(.fileNoSuchFile)), .other)
    }

    /// The server's text never reaches the message: it is untrusted.
    func testMessagesAreFixedText() {
        let fromServer = UserFacingError(VaultError.Server(status: 400, message: "server text"))
        XCTAssertFalse(fromServer.message.contains("server text"))
        XCTAssertTrue(fromServer.message.contains("400"))
        XCTAssertEqual(UserFacingError.passwordHidden.message, String(localized: "Hidden by your organization"))
    }
}
