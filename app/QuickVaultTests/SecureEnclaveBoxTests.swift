import CryptoKit
import Foundation
import XCTest
@testable import QuickVault

/// The real Secure Enclave box in the ad-hoc signed test host. These tests only make a key
/// and seal with its public key: they never use the private key, so no Touch ID prompt
/// shows. The key reference goes with the box at the end of each test (no Keychain item).
final class SecureEnclaveBoxTests: XCTestCase {
    func testMakesKeyAndSealsWithoutPrompt() throws {
        try XCTSkipUnless(SecureEnclave.isAvailable, "No Secure Enclave on this Mac")
        let createdAt = Date(timeIntervalSince1970: 1_800_000_000)
        var box: SecureEnclaveBox? = try SecureEnclaveBox(accountId: "a1", createdAt: createdAt)
        let key = Data((0..<64).map { UInt8($0) })

        let first = try XCTUnwrap(box).seal(key)
        let second = try XCTUnwrap(box).seal(key)

        XCTAssertEqual(first.ephemeralPublicKey.count, 64, "Raw P-256 public key")
        XCTAssertEqual(first.ciphertext.count, 12 + key.count + 16, "Nonce, ciphertext, tag")
        XCTAssertNotEqual(first.ephemeralPublicKey, second.ephemeralPublicKey, "A new ephemeral key each time")
        XCTAssertNil(first.ciphertext.range(of: key), "No plain key bytes in the sealed key")
        box = nil
    }

    func testAssociatedDataIsAccountIdAndBigEndianSeconds() {
        let data = SecureEnclaveBox.associatedData(
            accountId: "a1", createdAt: Date(timeIntervalSince1970: 0x0102_0304))
        XCTAssertEqual(Array(data), Array("a1".utf8) + [0, 0, 0, 0, 1, 2, 3, 4])
    }

    func testHKDFInfo() {
        XCTAssertEqual(SecureEnclaveBox.info, Data("QuickVault Touch ID v1".utf8))
    }
}
