import Foundation
import QuickVaultCore

/// The app's view of one core login (`QuickVaultCore.Login`), so the tests can fake it.
/// `CoreLogin` is the real one; `VaultAPI.makeLogin` and `makeResumeLogin` make it.
///
/// - Every call throws `UserFacingError`, never the raw `VaultError`.
/// - Secrets (passwords, codes, pasted addresses) pass through. Never log them.
@MainActor
protocol LoginAPI: AnyObject {
    func startPassword(email: String, password: String) async throws(UserFacingError) -> LoginStep
    /// Personal API key; the next step is `needsMasterPassword`.
    func startApiKey(clientId: String, clientSecret: String) async throws(UserFacingError) -> LoginStep
    /// Starts SSO: the address to open in the browser. Then call `waitSso`.
    func startSso(identifier: String, email: String?) async throws(UserFacingError) -> String
    /// Waits for the browser (up to five minutes). `cancelSso` ends it with `.other`.
    func waitSso() async throws(UserFacingError) -> LoginStep
    func cancelSso()
    func submitTwoFactor(provider: TwoFactorProvider, token: String) async throws(UserFacingError) -> LoginStep
    func sendEmailCode() async throws(UserFacingError)
    func duoUrl(provider: TwoFactorProvider) async throws(UserFacingError) -> String
    func submitDuoResult(pasted: String) async throws(UserFacingError) -> LoginStep
    func webauthnUrl() async throws(UserFacingError) -> String
    func submitWebauthnResult(pasted: String) async throws(UserFacingError) -> LoginStep
    func submitNewDeviceCode(code: String) async throws(UserFacingError) -> LoginStep
    func submitMasterPassword(password: String) async throws(UserFacingError) -> LoginStep
    /// Adds the new account (unlocked) and returns its id. Only after `.done`.
    func finish() async throws(UserFacingError) -> String
    /// The step of the last call. `nil` before a start and after the core ended the login
    /// (the round cap, `finish`).
    func step() async -> LoginStep?
}

/// The real `LoginAPI`: wraps the core `Login`. The core runs the network calls on its
/// own runtime; the main actor only awaits them.
@MainActor
final class CoreLogin: LoginAPI {
    /// The core object, for `Vault.resumeSession`.
    let login: Login

    init(_ login: Login) { self.login = login }

    func startPassword(email: String, password: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.startPassword(email: email, password: password) }
    }

    func startApiKey(clientId: String, clientSecret: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.startApiKey(clientId: clientId, clientSecret: clientSecret) }
    }

    func startSso(identifier: String, email: String?) async throws(UserFacingError) -> String {
        try await mapped { try await login.startSso(identifier: identifier, email: email) }
    }

    func waitSso() async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.waitSso() }
    }

    func cancelSso() { login.cancelSso() }

    func submitTwoFactor(provider: TwoFactorProvider, token: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.submitTwoFactor(provider: provider, token: token) }
    }

    func sendEmailCode() async throws(UserFacingError) {
        try await mapped { try await login.sendEmailCode() }
    }

    func duoUrl(provider: TwoFactorProvider) async throws(UserFacingError) -> String {
        try await mapped { try await login.duoUrl(provider: provider) }
    }

    func submitDuoResult(pasted: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.submitDuoResult(pasted: pasted) }
    }

    func webauthnUrl() async throws(UserFacingError) -> String {
        try await mapped { try await login.webauthnUrl() }
    }

    func submitWebauthnResult(pasted: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.submitWebauthnResult(pasted: pasted) }
    }

    func submitNewDeviceCode(code: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.submitNewDeviceCode(code: code) }
    }

    func submitMasterPassword(password: String) async throws(UserFacingError) -> LoginStep {
        try await mapped { try await login.submitMasterPassword(password: password) }
    }

    func finish() async throws(UserFacingError) -> String {
        try await mapped { try await login.finish() }
    }

    func step() async -> LoginStep? { await login.step() }

    private func mapped<T>(_ body: () async throws -> T) async throws(UserFacingError) -> T {
        do {
            return try await body()
        } catch {
            throw UserFacingError(any: error)
        }
    }
}
