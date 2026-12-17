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
        // GitHub-hosted runners are virtual Macs: isAvailable is true, but no key can be made.
        // CI sets TEST_RUNNER_QV_NO_SECURE_ENCLAVE=1 (xcodebuild removes the TEST_RUNNER_ prefix).
        try XCTSkipIf(
            ProcessInfo.processInfo.environment["QV_NO_SECURE_ENCLAVE"] == "1",
            "No usable Secure Enclave on this runner")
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

    // MARK: R18: the seal and open steps with a software P-256 key (no Secure Enclave)

    private static let key = Data((0..<64).map { UInt8($0) })
    private static let createdAt = Date(timeIntervalSince1970: 1_800_000_000)

    private func cipher(
        _ privateKey: P256.KeyAgreement.PrivateKey, accountId: String = "a1"
    ) -> KeyBoxCipher {
        KeyBoxCipher(
            publicKey: privateKey.publicKey,
            associatedData: SecureEnclaveBox.associatedData(accountId: accountId, createdAt: Self.createdAt))
    }

    func testSealOpenRoundTripWithSoftwareKey() throws {
        let privateKey = P256.KeyAgreement.PrivateKey()
        let cipher = cipher(privateKey)

        let sealed = try cipher.seal(Self.key)
        let opened = try cipher.open(sealed) { try privateKey.sharedSecretFromKeyAgreement(with: $0) }

        XCTAssertEqual(opened, Self.key)
        XCTAssertNil(sealed.ciphertext.range(of: Self.key))
    }

    func testOpenFailsWithWrongAssociatedData() throws {
        let privateKey = P256.KeyAgreement.PrivateKey()
        let sealed = try cipher(privateKey, accountId: "a1").seal(Self.key)

        XCTAssertThrowsError(
            try cipher(privateKey, accountId: "a2").open(sealed) {
                try privateKey.sharedSecretFromKeyAgreement(with: $0)
            }
        ) { XCTAssertEqual($0 as? KeyBoxError, .failed) }
    }

    func testOpenFailsWithTamperedCiphertext() throws {
        let privateKey = P256.KeyAgreement.PrivateKey()
        let cipher = cipher(privateKey)
        let sealed = try cipher.seal(Self.key)
        var bytes = sealed.ciphertext
        bytes[20] ^= 0x01
        let tampered = SealedKey(ephemeralPublicKey: sealed.ephemeralPublicKey, ciphertext: bytes)

        XCTAssertThrowsError(
            try cipher.open(tampered) { try privateKey.sharedSecretFromKeyAgreement(with: $0) }
        ) { XCTAssertEqual($0 as? KeyBoxError, .failed) }
    }

    func testOpenFailsWithOtherPrivateKey() throws {
        let privateKey = P256.KeyAgreement.PrivateKey()
        let other = P256.KeyAgreement.PrivateKey()
        let sealed = try cipher(privateKey).seal(Self.key)

        XCTAssertThrowsError(
            try cipher(privateKey).open(sealed) { try other.sharedSecretFromKeyAgreement(with: $0) }
        ) { XCTAssertEqual($0 as? KeyBoxError, .failed) }
    }
}
