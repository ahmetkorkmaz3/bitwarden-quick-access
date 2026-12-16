import QuickVaultCore
import XCTest
@testable import QuickVault

final class UserFacingErrorTests: XCTestCase {
    /// Every `VaultError` variant (15) maps to its own case.
    func testVaultErrorMapping() {
        let cases: [(VaultError, UserFacingError)] = [
            (.Locked, .locked),
            (.InvalidCredentials, .invalidCredentials),
            (.RepromptRequired, .repromptRequired),
            (.PasswordHidden, .passwordHidden),
            (.SessionExpired, .sessionExpired),
            (.KeyRotated, .keyRotated),
            (.AccountExists, .accountExists),
            (.UnknownAccount, .unknownAccount),
            (.UnknownItem, .unknownItem),
            (.RateLimited, .rateLimited),
            (.InsecureServerUrl, .insecureServerUrl),
            (.NoMasterPasswordKey, .noMasterPasswordKey),
            (.Network(message: "x"), .network),
            (.Server(status: 500, message: "x"), .server(status: 500)),
            (.Other(message: "x"), .other),
        ]
        XCTAssertEqual(cases.count, 15)
        for (vaultError, expected) in cases {
            XCTAssertEqual(UserFacingError(vaultError), expected, "\(vaultError)")
            XCTAssertEqual(UserFacingError(any: vaultError), expected, "\(vaultError)")
            XCTAssertFalse(expected.message.isEmpty)
        }
        XCTAssertEqual(Set(cases.map { $0.1.message }).count, 15, "each case has its own message")
        XCTAssertEqual(UserFacingError(any: CocoaError(.fileNoSuchFile)), .other)
        XCTAssertEqual(UserFacingError(any: UserFacingError.keyRotated), .keyRotated)
    }

    /// The server's text never reaches the message: it is untrusted.
    func testMessagesAreFixedText() {
        let fromServer = UserFacingError(VaultError.Server(status: 400, message: "server text"))
        XCTAssertFalse(fromServer.message.contains("server text"))
        XCTAssertTrue(fromServer.message.contains("400"))
        XCTAssertFalse(UserFacingError(VaultError.Network(message: "net text")).message.contains("net text"))
        XCTAssertFalse(UserFacingError(VaultError.Other(message: "core text")).message.contains("core text"))
        XCTAssertEqual(UserFacingError.passwordHidden.message, String(localized: "Hidden by your organization"))
    }
}
