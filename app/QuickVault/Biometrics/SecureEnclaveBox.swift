import CryptoKit
import Foundation
import LocalAuthentication
import os
import Security

/// A user key, sealed by a `KeyBox`. It holds no plain key bytes.
struct SealedKey: Equatable, Sendable {
    /// The raw P-256 public key of the ephemeral key of `seal` (empty in a fake box).
    let ephemeralPublicKey: Data
    /// The AES-GCM box: nonce, ciphertext and tag (`AES.GCM.SealedBox.combined`).
    let ciphertext: Data
}

enum KeyBoxError: Error, Equatable, Sendable {
    /// The user cancelled the Touch ID prompt (or chose the password), or the task was
    /// cancelled. The entry stays.
    case cancelled
    /// Any other failure: the biometry changed, a lockout, a broken entry. The entry goes.
    case failed
    /// This Mac has no Secure Enclave (no enrollment).
    case unavailable
}

/// Seals a user key so that only a Touch ID check opens it again.
///
/// - `seal` runs without a prompt. The caller zeroes its own buffer after the call; the box
///   must not keep the `Data` it gets.
/// - `open` shows the Touch ID prompt with `reason`. It returns a new buffer that the caller
///   owns and zeroes. It observes Task cancellation and then throws `cancelled`.
protocol KeyBox: Sendable {
    func seal(_ data: Data) throws -> SealedKey
    func open(_ sealed: SealedKey, reason: String) async throws -> Data
}

/// The real `KeyBox`: one Secure Enclave P-256 key per Touch ID entry.
///
/// The private key never leaves the Secure Enclave. CryptoKit keeps no Keychain item for
/// it: `keyReference` is an encrypted reference that only this Mac's Secure Enclave can use.
/// When the box goes (the entry is removed), the reference goes and the key is unusable.
///
/// - Access: `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, `.privateKeyUsage` and
///   `.biometryCurrentSet`. A change of the enrolled fingers makes the key unusable. Making
///   the key does not prompt. Only a use of the key needs Touch ID.
/// - Seal: an ephemeral P-256 key agreement with the Secure Enclave public key, HKDF-SHA256
///   (info `"QuickVault Touch ID v1"`, salt: the ephemeral public key), then AES-GCM. The
///   associated data is the account id (UTF-8) and the creation time (seconds since 1970,
///   8 bytes big-endian).
/// - Open: Touch ID (an `LAContext` with the reason), then the Secure Enclave key agreement
///   with the stored ephemeral public key through the same context, so there is one prompt.
final class SecureEnclaveBox: KeyBox, @unchecked Sendable {
    // @unchecked Sendable: all stored properties are constants, and `SecAccessControl` is an
    // immutable Core Foundation object.

    static let info = Data("QuickVault Touch ID v1".utf8)

    private let keyReference: Data
    private let accessControl: SecAccessControl
    private let cipher: KeyBoxCipher

    init(accountId: String, createdAt: Date) throws {
        guard SecureEnclave.isAvailable else { throw KeyBoxError.unavailable }
        var error: Unmanaged<CFError>?
        guard let accessControl = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .biometryCurrentSet], &error)
        else {
            error?.release()
            throw KeyBoxError.failed
        }
        let key: SecureEnclave.P256.KeyAgreement.PrivateKey
        do {
            key = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: accessControl)
        } catch {
            Self.logger.error("Secure Enclave key creation failed")
            throw KeyBoxError.failed
        }
        self.accessControl = accessControl
        keyReference = key.dataRepresentation
        cipher = KeyBoxCipher(
            publicKey: key.publicKey,
            associatedData: Self.associatedData(accountId: accountId, createdAt: createdAt))
    }

    static func associatedData(accountId: String, createdAt: Date) -> Data {
        var data = Data(accountId.utf8)
        let seconds = Int64(createdAt.timeIntervalSince1970.rounded(.down))
        withUnsafeBytes(of: seconds.bigEndian) { data.append(contentsOf: $0) }
        return data
    }

    func seal(_ data: Data) throws -> SealedKey {
        try cipher.seal(data)
    }

    @concurrent
    func open(_ sealed: SealedKey, reason: String) async throws -> Data {
        let context = ContextHolder()
        return try await withTaskCancellationHandler {
            try await open(sealed, reason: reason, context: context.context)
        } onCancel: {
            context.context.invalidate()
        }
    }

    private func open(_ sealed: SealedKey, reason: String, context: LAContext) async throws -> Data {
        if Task.isCancelled { throw KeyBoxError.cancelled }
        context.localizedReason = reason
        // No "Use Password" button in the system prompt: the app asks for the master password.
        context.localizedFallbackTitle = ""
        do {
            _ = try await context.evaluateAccessControl(
                accessControl, operation: .useKeyKeyExchange, localizedReason: reason)
        } catch {
            if Task.isCancelled { throw KeyBoxError.cancelled }
            throw Self.mapped(error)
        }
        if Task.isCancelled { throw KeyBoxError.cancelled }

        // The prompt has returned: from here to the vault call is the `TouchIDUnlock` interval.
        TouchIDSignpost.begin()
        do {
            let privateKey = try SecureEnclave.P256.KeyAgreement.PrivateKey(
                dataRepresentation: keyReference, authenticationContext: context)
            return try cipher.open(sealed) { try privateKey.sharedSecretFromKeyAgreement(with: $0) }
        } catch {
            TouchIDSignpost.end()
            if Task.isCancelled { throw KeyBoxError.cancelled }
            Self.logger.error("Secure Enclave open failed")
            throw KeyBoxError.failed
        }
    }

    /// Cancel (the user, the app, the system) and the password choice keep the entry. Every
    /// other Touch ID error removes it.
    private static func mapped(_ error: any Error) -> KeyBoxError {
        guard let error = error as? LAError else { return .failed }
        switch error.code {
        case .userCancel, .appCancel, .systemCancel, .userFallback:
            return .cancelled
        default:
            logger.error("Touch ID check failed, code \(error.code.rawValue, privacy: .public)")
            return .failed
        }
    }

    private static let logger = Logger(subsystem: "org.quickvault.QuickVault", category: "touchid")
}

/// The seal and open steps of `SecureEnclaveBox`, without the Secure Enclave: the private
/// key agreement is a parameter of `open`, so the tests run it with a software P-256 key
/// (ruling R18).
///
/// Seal: an ephemeral P-256 key agreement with `publicKey`, HKDF-SHA256 (info
/// `SecureEnclaveBox.info`, salt: the ephemeral public key), then AES-GCM with
/// `associatedData`. Every failure is `KeyBoxError.failed`.
struct KeyBoxCipher: Sendable {
    let publicKey: P256.KeyAgreement.PublicKey
    let associatedData: Data

    func seal(_ data: Data) throws(KeyBoxError) -> SealedKey {
        let ephemeral = P256.KeyAgreement.PrivateKey()
        let salt = ephemeral.publicKey.rawRepresentation
        do {
            let shared = try ephemeral.sharedSecretFromKeyAgreement(with: publicKey)
            let key = Self.symmetricKey(shared, salt: salt)
            let box = try AES.GCM.seal(data, using: key, authenticating: associatedData)
            guard let combined = box.combined else { throw KeyBoxError.failed }
            return SealedKey(ephemeralPublicKey: salt, ciphertext: combined)
        } catch {
            throw .failed
        }
    }

    /// `agree` is the private half of the key agreement with the sealed ephemeral public key.
    func open(
        _ sealed: SealedKey,
        agree: (P256.KeyAgreement.PublicKey) throws -> SharedSecret
    ) throws(KeyBoxError) -> Data {
        do {
            let ephemeral = try P256.KeyAgreement.PublicKey(rawRepresentation: sealed.ephemeralPublicKey)
            let shared = try agree(ephemeral)
            let key = Self.symmetricKey(shared, salt: sealed.ephemeralPublicKey)
            let box = try AES.GCM.SealedBox(combined: sealed.ciphertext)
            return try AES.GCM.open(box, using: key, authenticating: associatedData)
        } catch {
            throw .failed
        }
    }

    private static func symmetricKey(_ shared: SharedSecret, salt: Data) -> SymmetricKey {
        shared.hkdfDerivedSymmetricKey(
            using: SHA256.self, salt: salt, sharedInfo: SecureEnclaveBox.info, outputByteCount: 32)
    }
}

/// Lets the cancellation handler invalidate the context from another thread.
/// `LAContext.invalidate()` may be called from any thread.
private final class ContextHolder: @unchecked Sendable {
    let context = LAContext()
}

/// The `TouchIDUnlock` interval (Instruments, Points of Interest): from the return of the
/// Touch ID prompt to the end of the vault call. The goal is under 100 ms. Touch ID checks
/// do not overlap, so the interval uses the exclusive signpost id.
enum TouchIDSignpost {
    private static let log = OSLog(subsystem: "org.quickvault.QuickVault", category: .pointsOfInterest)

    static func begin() {
        os_signpost(.begin, log: log, name: "TouchIDUnlock", signpostID: .exclusive)
    }

    static func end() {
        os_signpost(.end, log: log, name: "TouchIDUnlock", signpostID: .exclusive)
    }
}
