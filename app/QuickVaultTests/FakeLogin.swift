import Foundation
import QuickVaultCore
@testable import QuickVault

/// A `LoginAPI` with no network. Each call is recorded; the next step of each call comes
/// from a queue (`steps`) or a fixed error. The recorded values are test values only.
@MainActor
final class FakeLogin: LoginAPI {
    enum Call: Equatable {
        case startPassword(email: String, password: String)
        case startApiKey(clientId: String, clientSecret: String)
        case startSso(identifier: String, email: String?)
        case waitSso
        case cancelSso
        case submitTwoFactor(TwoFactorProvider, token: String)
        case sendEmailCode
        case duoUrl(TwoFactorProvider)
        case submitDuoResult(String)
        case webauthnUrl
        case submitWebauthnResult(String)
        case submitNewDeviceCode(String)
        case submitMasterPassword(String)
        case finish
    }

    private(set) var calls: [Call] = []
    /// The steps the step-returning calls give, in order. Empty: `.done`.
    var steps: [LoginStep] = []
    /// When set, the next call that can fail throws it (once).
    var nextError: UserFacingError?
    /// When set, `finish` throws it.
    var finishError: UserFacingError?
    /// The account id `finish` returns.
    var accountId = "new-account"
    var ssoURL = "https://vault.example.test/sso"
    var duoAddress = "https://duo.example.test/frame"
    var webauthnAddress = "https://connector.example.test/webauthn"
    /// `waitSso` waits until `cancelSso` or `completeSso()`.
    private var ssoWaiter: CheckedContinuation<Void, Never>?
    private var ssoCancelled = false
    /// The core ended the login (the round cap): `step()` is `nil`.
    var ended = false
    private var lastStep: LoginStep?
    /// True: `finish` waits until `releaseFinish()`.
    var holdFinish = false
    private var finishWaiter: CheckedContinuation<Void, Never>?
    var isFinishHeld: Bool { finishWaiter != nil }
    /// Runs in `finish` before it returns (the fake vault lists the account).
    var onFinish: () -> Void = {}

    func releaseFinish() {
        finishWaiter?.resume()
        finishWaiter = nil
    }

    func step() async -> LoginStep? { ended ? nil : lastStep }

    private func nextStep(_ call: Call) throws(UserFacingError) -> LoginStep {
        calls.append(call)
        try failIfSet()
        lastStep = steps.isEmpty ? .done : steps.removeFirst()
        return lastStep!
    }

    private func failIfSet() throws(UserFacingError) {
        if let error = nextError {
            nextError = nil
            throw error
        }
    }

    func startPassword(email: String, password: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.startPassword(email: email, password: password))
    }

    func startApiKey(clientId: String, clientSecret: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.startApiKey(clientId: clientId, clientSecret: clientSecret))
    }

    func startSso(identifier: String, email: String?) async throws(UserFacingError) -> String {
        calls.append(.startSso(identifier: identifier, email: email))
        try failIfSet()
        return ssoURL
    }

    func waitSso() async throws(UserFacingError) -> LoginStep {
        calls.append(.waitSso)
        if !ssoCancelled {
            await withCheckedContinuation { ssoWaiter = $0 }
        }
        if ssoCancelled { throw .other }
        try failIfSet()
        return steps.isEmpty ? .done : steps.removeFirst()
    }

    /// The browser came back: `waitSso` returns its step.
    func completeSso() {
        ssoWaiter?.resume()
        ssoWaiter = nil
    }

    var isWaitingForSso: Bool { ssoWaiter != nil }

    func cancelSso() {
        calls.append(.cancelSso)
        ssoCancelled = true
        ssoWaiter?.resume()
        ssoWaiter = nil
    }

    func submitTwoFactor(provider: TwoFactorProvider, token: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.submitTwoFactor(provider, token: token))
    }

    func sendEmailCode() async throws(UserFacingError) {
        calls.append(.sendEmailCode)
        try failIfSet()
    }

    func duoUrl(provider: TwoFactorProvider) async throws(UserFacingError) -> String {
        calls.append(.duoUrl(provider))
        try failIfSet()
        return duoAddress
    }

    func submitDuoResult(pasted: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.submitDuoResult(pasted))
    }

    func webauthnUrl() async throws(UserFacingError) -> String {
        calls.append(.webauthnUrl)
        try failIfSet()
        return webauthnAddress
    }

    func submitWebauthnResult(pasted: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.submitWebauthnResult(pasted))
    }

    func submitNewDeviceCode(code: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.submitNewDeviceCode(code))
    }

    func submitMasterPassword(password: String) async throws(UserFacingError) -> LoginStep {
        try nextStep(.submitMasterPassword(password))
    }

    func finish() async throws(UserFacingError) -> String {
        calls.append(.finish)
        if holdFinish {
            await withCheckedContinuation { finishWaiter = $0 }
        }
        try failIfSet()
        if let finishError { throw finishError }
        onFinish()
        return accountId
    }
}
