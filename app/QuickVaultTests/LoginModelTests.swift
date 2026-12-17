import Foundation
import QuickVaultCore
import XCTest
@testable import QuickVault

/// The login steps with a fake login: no network, no browser (the URL opener records).
/// The passwords and codes here are test values only.
@MainActor
final class LoginModelTests: XCTestCase {
    private var vault: FakeVault!
    private var state: AppState!
    private var login: FakeLogin!
    private var opened: [URL] = []
    private var finished: [String] = []

    override func setUp() async throws {
        vault = FakeVault()
        login = FakeLogin()
        vault.login = login
        state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        opened = []
        finished = []
    }

    private func makeModel(resume: AccountView? = nil) -> LoginModel {
        let model = LoginModel(
            appState: state, resume: resume, openURL: { [unowned self] in opened.append($0) })
        model.onFinished = { [unowned self] in finished.append($0) }
        return model
    }

    /// A model on the credentials screen for the US server.
    private func modelAtCredentials() -> LoginModel {
        let model = makeModel()
        model.serverOption = .us
        model.continueFromServer()
        return model
    }

    private func twoFactor(
        _ providers: [TwoFactorProvider], emailSent: Bool = false, selfHostedWebauthn: Bool = false
    ) -> LoginStep {
        .needsTwoFactor(providers: providers, emailSentByServer: emailSent, selfHostedWebauthn: selfHostedWebauthn)
    }

    private func startPasswordLogin(_ model: LoginModel) async {
        model.email = "user@example.test"
        model.password = "test-password"
        await model.start()
    }

    // MARK: Brief tests

    func testPasswordLoginHappyPath() async {
        let model = makeModel()
        XCTAssertEqual(model.screen, .server)
        model.serverOption = .eu
        model.continueFromServer()
        XCTAssertEqual(vault.madeLogins, [.eu])
        XCTAssertEqual(model.screen, .credentials)

        await startPasswordLogin(model)

        XCTAssertEqual(login.calls, [
            .startPassword(email: "user@example.test", password: "test-password"), .finish,
        ])
        XCTAssertEqual(finished, ["new-account"])
        XCTAssertEqual(model.screen, .done)
        XCTAssertNil(model.error)
        XCTAssertEqual(model.password, "", "The password is cleared after the submit")
        XCTAssertFalse(model.isBusy)
    }

    // Plan 6: the header of the login window shows "Step N of M".
    func testStepIndexFollowsLoginSteps() async {
        let model = makeModel()
        XCTAssertEqual(model.stepIndex?.current, 1)
        XCTAssertEqual(model.stepIndex?.total, 2)
        model.serverOption = .us
        model.continueFromServer()
        XCTAssertEqual(model.stepIndex?.current, 2)
        XCTAssertEqual(model.stepIndex?.total, 2)
        login.steps = [twoFactor([.authenticator])]
        await startPasswordLogin(model)
        XCTAssertEqual(model.stepIndex?.current, 3)
        XCTAssertEqual(model.stepIndex?.total, 3)
    }

    func testStepIndexIsNilOffThePasswordPath() {
        let model = modelAtCredentials()
        model.method = .sso
        XCTAssertNil(model.stepIndex)
        XCTAssertNil(makeModel(resume: FakeVault.account("a1", email: "a@example.com", unlocked: false)).stepIndex)
    }

    func testTwoFactorStepShowsProviders() async {
        let model = modelAtCredentials()
        login.steps = [twoFactor([.authenticator, .email, .duo])]

        await startPasswordLogin(model)

        XCTAssertEqual(model.screen, .twoFactor)
        XCTAssertEqual(model.providers, [.authenticator, .email, .duo])
        XCTAssertEqual(model.selectedProvider, .authenticator)
        XCTAssertTrue(model.needsCode)
        XCTAssertTrue(finished.isEmpty)

        model.code = "123456"
        await model.submitTwoFactor()

        XCTAssertEqual(login.calls.suffix(2), [.submitTwoFactor(.authenticator, token: "123456"), .finish])
        XCTAssertEqual(model.code, "")
        XCTAssertEqual(finished, ["new-account"])
    }

    func testEmailResendCallsSendCode() async {
        let model = modelAtCredentials()
        login.steps = [twoFactor([.email], emailSent: true)]
        await startPasswordLogin(model)
        XCTAssertEqual(model.selectedProvider, .email)
        XCTAssertTrue(model.emailSentByServer)
        XCTAssertTrue(model.canResendEmail)

        await model.sendEmailCodeAgain()

        XCTAssertEqual(login.calls.last, .sendEmailCode)
        XCTAssertNil(model.error)
        XCTAssertEqual(model.screen, .twoFactor)
    }

    func testDuoPasteSubmitsResult() async {
        let model = modelAtCredentials()
        login.steps = [twoFactor([.duo])]
        await startPasswordLogin(model)
        XCTAssertFalse(model.needsCode)
        XCTAssertFalse(model.awaitingPaste)

        await model.openInBrowser()

        XCTAssertEqual(login.calls.last, .duoUrl(.duo))
        XCTAssertEqual(opened, [URL(string: login.duoAddress)!])
        XCTAssertTrue(model.awaitingPaste)

        model.pastedAddress = "https://localhost:8080/duo-callback?code=test-code&state=s"
        await model.submitPastedAddress()

        XCTAssertEqual(login.calls.suffix(2), [
            .submitDuoResult("https://localhost:8080/duo-callback?code=test-code&state=s"), .finish,
        ])
        XCTAssertEqual(model.pastedAddress, "", "The pasted address holds a code: it is cleared")
        XCTAssertEqual(finished, ["new-account"])
    }

    func testSelfHostedWebAuthnNeedsConsent() async {
        let model = makeModel()
        model.serverOption = .selfHosted
        model.serverURL = "https://vault.example.test"
        model.continueFromServer()
        XCTAssertEqual(vault.madeLogins, [.selfHosted(url: "https://vault.example.test")])
        login.steps = [twoFactor([.webAuthn], selfHostedWebauthn: true)]
        await startPasswordLogin(model)
        XCTAssertTrue(model.needsWebauthnConsent)
        XCTAssertFalse(model.canOpenInBrowser)

        await model.openInBrowser()
        XCTAssertTrue(opened.isEmpty, "No browser without the consent")
        XCTAssertFalse(login.calls.contains(.webauthnUrl))

        model.webauthnConsent = true
        XCTAssertTrue(model.canOpenInBrowser)
        await model.openInBrowser()
        XCTAssertEqual(opened, [URL(string: login.webauthnAddress)!])
        XCTAssertTrue(model.awaitingPaste)

        model.pastedAddress = "https://localhost/webauthn-callback?data=test"
        await model.submitPastedAddress()
        XCTAssertEqual(login.calls.suffix(2), [
            .submitWebauthnResult("https://localhost/webauthn-callback?data=test"), .finish,
        ])
    }

    func testNewDeviceCodeStep() async {
        let model = modelAtCredentials()
        login.steps = [.needsNewDeviceCode]
        await startPasswordLogin(model)
        XCTAssertEqual(model.screen, .newDeviceCode)

        model.code = "998877"
        await model.submitNewDeviceCode()

        XCTAssertEqual(login.calls.suffix(2), [.submitNewDeviceCode("998877"), .finish])
        XCTAssertEqual(model.code, "")
        XCTAssertEqual(finished, ["new-account"])
    }

    func testApiKeyAsksMasterPassword() async {
        let model = modelAtCredentials()
        model.method = .apiKey
        model.clientId = "user.test-client"
        model.clientSecret = "test-secret"
        login.steps = [.needsMasterPassword]

        await model.start()

        XCTAssertEqual(login.calls, [.startApiKey(clientId: "user.test-client", clientSecret: "test-secret")])
        XCTAssertEqual(model.screen, .masterPassword)
        XCTAssertEqual(model.clientSecret, "")

        model.masterPassword = "test-master"
        await model.submitMasterPassword()

        XCTAssertEqual(login.calls.suffix(2), [.submitMasterPassword("test-master"), .finish])
        XCTAssertEqual(model.masterPassword, "")
        XCTAssertEqual(finished, ["new-account"])
    }

    func testInsecureServerUrlShowsError() {
        let model = makeModel()
        model.serverOption = .selfHosted
        model.serverURL = "http://vault.example.test"
        vault.makeLoginError = .insecureServerUrl

        model.continueFromServer()

        XCTAssertEqual(model.error, .insecureServerUrl)
        XCTAssertEqual(model.screen, .server)
        XCTAssertEqual(model.error?.message, String(localized: "The server address must start with https://."))
    }

    func testAccountExistsShowsError() async {
        let model = modelAtCredentials()
        login.finishError = .accountExists

        await startPasswordLogin(model)

        XCTAssertEqual(model.error, .accountExists)
        XCTAssertNotEqual(model.screen, .done)
        XCTAssertTrue(finished.isEmpty)
        XCTAssertFalse(model.isBusy)
    }

    // MARK: More

    func testWrongPasswordKeepsCredentialsScreen() async {
        let model = modelAtCredentials()
        login.nextError = .invalidCredentials

        await startPasswordLogin(model)

        XCTAssertEqual(model.error, .invalidCredentials)
        XCTAssertEqual(model.screen, .credentials)
        XCTAssertEqual(model.password, "")
        XCTAssertEqual(model.email, "user@example.test", "The e-mail stays")
    }

    func testSsoOpensBrowserAndWaits() async throws {
        let model = modelAtCredentials()
        model.method = .sso
        model.ssoIdentifier = "example-org"
        login.steps = [.needsMasterPassword]

        let task = Task { await model.start() }
        while !login.isWaitingForSso { await Task.yield() }
        XCTAssertEqual(model.screen, .waitingForBrowser)
        XCTAssertEqual(opened, [URL(string: login.ssoURL)!])
        XCTAssertEqual(login.calls, [.startSso(identifier: "example-org", email: nil), .waitSso])

        login.completeSso()
        await task.value
        XCTAssertEqual(model.screen, .masterPassword)
    }

    func testSsoCancelCallsCancelSso() async {
        let model = modelAtCredentials()
        model.method = .sso
        model.ssoIdentifier = "example-org"

        let task = Task { await model.start() }
        while !login.isWaitingForSso { await Task.yield() }
        model.cancelBrowserWait()
        await task.value

        XCTAssertTrue(login.calls.contains(.cancelSso))
        XCTAssertEqual(model.screen, .credentials)
        XCTAssertNil(model.error, "A cancel shows no error")
        XCTAssertTrue(finished.isEmpty)
    }

    func testResumeSessionUsesAccountLogin() async {
        let account = FakeVault.account("a1", email: "user@example.test", unlocked: true)
        let model = makeModel(resume: account)
        XCTAssertEqual(vault.resumeLoginAccounts, ["a1"])
        XCTAssertEqual(model.screen, .credentials)
        XCTAssertEqual(model.email, "user@example.test")

        model.password = "test-password"
        await model.start()

        XCTAssertFalse(login.calls.contains(.finish), "A resume does not make a new account")
        XCTAssertEqual(vault.resumedSessions, ["a1"])
        XCTAssertEqual(finished, ["a1"])
    }

    func testCloseClearsSecrets() {
        let model = modelAtCredentials()
        model.password = "test-password"
        model.clientSecret = "test-secret"
        model.code = "123456"
        model.pastedAddress = "https://localhost/?code=x"
        model.masterPassword = "test-master"

        model.close()

        XCTAssertEqual(model.password, "")
        XCTAssertEqual(model.clientSecret, "")
        XCTAssertEqual(model.code, "")
        XCTAssertEqual(model.pastedAddress, "")
        XCTAssertEqual(model.masterPassword, "")
    }

    // MARK: Fix round 1 (R19 and the round cap)

    private let newAccount = FakeVault.account("new-account", email: "user@example.test", unlocked: false)

    /// The fake core adds the account at `finish`: unlocked, or locked after a lock event.
    private func listAccountAtFinish(unlocked: Bool) {
        login.onFinish = { [unowned self] in
            var account = newAccount
            account.unlocked = unlocked
            vault.accountList.append(account)
        }
    }

    func testLockDuringLoginFinishRefreshesAccounts() async {
        let model = modelAtCredentials()
        login.holdFinish = true
        // The core sees the lock too (R19): the account is added locked.
        listAccountAtFinish(unlocked: false)

        let task = Task { await startPasswordLogin(model) }
        while !login.isFinishHeld { await Task.yield() }
        state.lockAll()
        login.releaseFinish()
        await task.value

        XCTAssertTrue(finished.isEmpty, "No onFinished: no Touch ID enrollment, no panel")
        XCTAssertEqual(state.accounts.map(\.id), ["new-account"], "The list is read again")
        XCTAssertFalse(state.accounts[0].unlocked)
        // R20: "Signed in. Unlock to continue." replaces the bare "locked" error.
        XCTAssertTrue(model.signedInLocked)
        XCTAssertNil(model.error)
        XCTAssertEqual(model.password, "")
    }

    // MARK: Fix round 2 (R20)

    func testFinishOfLockedAccountOpensUnlock() async {
        var needsUnlock: [AccountView] = []
        let model = modelAtCredentials()
        model.onNeedsUnlock = { needsUnlock.append($0) }
        // The core added the account locked (a lock event raced the login).
        listAccountAtFinish(unlocked: false)

        await startPasswordLogin(model)

        XCTAssertTrue(finished.isEmpty, "No \"Signed in.\" and no Touch ID enrollment")
        XCTAssertEqual(needsUnlock.map(\.id), ["new-account"], "The unlock window opens for the account")
        XCTAssertTrue(model.signedInLocked)
        XCTAssertEqual(model.screen, .done)
        XCTAssertNil(model.error)
        XCTAssertEqual(model.password, "")
    }

    func testFinishOfUnlockedAccountDoesNotOpenUnlock() async {
        var needsUnlock: [AccountView] = []
        let model = modelAtCredentials()
        model.onNeedsUnlock = { needsUnlock.append($0) }
        listAccountAtFinish(unlocked: true)

        await startPasswordLogin(model)

        XCTAssertEqual(finished, ["new-account"])
        XCTAssertTrue(needsUnlock.isEmpty)
        XCTAssertFalse(model.signedInLocked)
    }

    func testResumeRefusedWithLockedOpensUnlock() async {
        let account = FakeVault.account("a1", email: "user@example.test", unlocked: false)
        vault.accountList = [account]
        state.refreshAccounts()
        vault.resumeSessionError = .locked
        var needsUnlock: [AccountView] = []
        let model = makeModel(resume: account)
        model.onNeedsUnlock = { needsUnlock.append($0) }

        model.password = "test-password"
        await model.start()

        XCTAssertEqual(vault.resumedSessions, ["a1"])
        XCTAssertTrue(finished.isEmpty)
        XCTAssertEqual(needsUnlock.map(\.id), ["a1"], "No dead end: the unlock window opens")
        XCTAssertFalse(model.signedInLocked, "The new session was not taken")
        XCTAssertEqual(model.password, "")
    }

    func testClosedWindowLoginStillRefreshesAccounts() async {
        let model = modelAtCredentials()
        login.holdFinish = true
        listAccountAtFinish(unlocked: true)

        let task = Task { await startPasswordLogin(model) }
        while !login.isFinishHeld { await Task.yield() }
        model.close()
        login.releaseFinish()
        await task.value

        XCTAssertTrue(finished.isEmpty)
        XCTAssertEqual(state.accounts.map(\.id), ["new-account"], "The timers see the added account")
        XCTAssertTrue(state.anyUnlocked)
    }

    func testRoundCapOffersStartAgain() async {
        let model = modelAtCredentials()
        login.steps = [twoFactor([.authenticator])]
        await startPasswordLogin(model)
        XCTAssertEqual(model.screen, .twoFactor)

        // The core ends the login after too many rounds: `.other`, and no step any more.
        login.nextError = .other
        login.ended = true
        model.code = "000000"
        await model.submitTwoFactor()

        XCTAssertTrue(model.needsRestart)
        XCTAssertNil(model.error)
        XCTAssertEqual(LoginModel.restartMessage, String(localized: "Too many attempts. Start again."))
        // The used-up login is not called again.
        let calls = login.calls.count
        model.code = "111111"
        await model.submitTwoFactor()
        XCTAssertEqual(login.calls.count, calls)

        let fresh = FakeLogin()
        vault.login = fresh
        model.startAgain()

        XCTAssertFalse(model.needsRestart)
        XCTAssertEqual(model.screen, .credentials)
        XCTAssertEqual(vault.madeLogins, [.us, .us], "A new login on the same server")
        model.email = "user@example.test"
        model.password = "test-password"
        await model.start()
        XCTAssertEqual(fresh.calls.first, .startPassword(email: "user@example.test", password: "test-password"))
        XCTAssertEqual(finished, ["new-account"])
    }

    func testRoundCapInResumeMakesNewAccountLogin() async {
        let account = FakeVault.account("a1", email: "user@example.test", unlocked: true)
        let model = makeModel(resume: account)
        login.steps = [.needsNewDeviceCode]
        model.password = "test-password"
        await model.start()
        login.nextError = .other
        login.ended = true
        model.code = "123456"
        await model.submitNewDeviceCode()
        XCTAssertTrue(model.needsRestart)

        model.startAgain()

        XCTAssertEqual(vault.resumeLoginAccounts, ["a1", "a1"])
        XCTAssertEqual(model.screen, .credentials)
    }

    func testOtherErrorWithLiveLoginIsAnError() async {
        let model = modelAtCredentials()
        login.steps = [twoFactor([.authenticator])]
        await startPasswordLogin(model)
        login.nextError = .other
        model.code = "000000"
        await model.submitTwoFactor()

        XCTAssertFalse(model.needsRestart, "The login still has its step")
        XCTAssertEqual(model.error, .other)
    }

    func testResumeLoginUnavailableShowsClose() {
        vault.makeLoginError = .unknownAccount
        let account = FakeVault.account("a1", email: "user@example.test", unlocked: true)
        let model = makeModel(resume: account)
        var closes = 0
        model.onClose = { closes += 1 }

        XCTAssertEqual(model.screen, .unavailable)
        XCTAssertEqual(model.error, .unknownAccount)
        model.continueFromServer()
        XCTAssertEqual(model.screen, .unavailable, "No dead Continue")
        model.requestClose()
        XCTAssertEqual(closes, 1)
    }

    // MARK: Task 11 fix round 1

    func testLockDuringLoginWithUnlockedAccountFinishesNormally() async {
        var needsUnlock: [AccountView] = []
        let model = modelAtCredentials()
        model.onNeedsUnlock = { needsUnlock.append($0) }
        login.holdFinish = true
        // The lock came, but the refreshed account is unlocked: the normal path.
        listAccountAtFinish(unlocked: true)

        let task = Task { await startPasswordLogin(model) }
        while !login.isFinishHeld { await Task.yield() }
        state.lockAll()
        login.releaseFinish()
        await task.value

        XCTAssertEqual(finished, ["new-account"], "\"Signed in.\"")
        XCTAssertTrue(needsUnlock.isEmpty)
        XCTAssertFalse(model.signedInLocked)
        XCTAssertNil(model.error)
    }

    func testResumeEndingLockedClearsSignInAgainWarning() async {
        let account = FakeVault.account("a1", email: "user@example.test", unlocked: false)
        vault.accountList = [account]
        state.refreshAccounts()
        state.markSessionExpired("a1")
        var needsUnlock: [AccountView] = []
        let model = makeModel(resume: account)
        model.onNeedsUnlock = { needsUnlock.append($0) }

        model.password = "test-password"
        await model.start()

        XCTAssertEqual(vault.resumedSessions, ["a1"])
        XCTAssertTrue(model.signedInLocked)
        XCTAssertEqual(needsUnlock.map(\.id), ["a1"])
        XCTAssertFalse(state.sessionExpiredAccounts.contains("a1"), "The new session was taken")
    }
}
