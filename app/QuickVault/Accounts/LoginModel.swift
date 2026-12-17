import Foundation
import QuickVaultCore

/// The steps of the login window: the server, the method (e-mail and password, API key or
/// SSO), then the core's `LoginStep`s until `.done`.
///
/// - New account: `finish()` adds the account (unlocked). Resume (`resume` is set, ruling
///   R3): the server and device are the account's, and `vault.resumeSession` takes the new
///   session.
/// - Secrets (passwords, codes, the client secret, pasted addresses) live only in the
///   fields while they are used: each submit and `close()` empties them. Nothing here is
///   logged.
/// - The errors are the fixed `UserFacingError` messages.
@MainActor
final class LoginModel: ObservableObject {
    enum ServerOption: Hashable, CaseIterable {
        case us, eu, selfHosted
    }

    enum Method: Hashable, CaseIterable {
        case password, apiKey, sso
    }

    enum Screen: Equatable {
        case server
        case credentials
        /// SSO: the browser is open; Cancel calls `cancelSso`.
        case waitingForBrowser
        case twoFactor
        case newDeviceCode
        /// API key and SSO logins: the master password, to decrypt.
        case masterPassword
        case done
    }

    // MARK: Fields

    @Published var serverOption: ServerOption = .us
    @Published var serverURL = ""
    @Published var method: Method = .password
    @Published var email = ""
    @Published var password = ""
    @Published var clientId = ""
    @Published var clientSecret = ""
    @Published var ssoIdentifier = ""
    /// The two-step code or the new device code.
    @Published var code = ""
    /// The address the Duo or WebAuthn page returned to. It holds a code: never log it.
    @Published var pastedAddress = ""
    @Published var masterPassword = ""
    /// Self-hosted WebAuthn: the result passes through bitwarden.com. The browser opens only
    /// after this consent (Plan 1 rule).
    @Published var webauthnConsent = false
    @Published var selectedProvider: TwoFactorProvider? {
        didSet { if selectedProvider != oldValue { awaitingPaste = false } }
    }

    // MARK: State

    @Published private(set) var screen: Screen
    @Published private(set) var providers: [TwoFactorProvider] = []
    @Published private(set) var emailSentByServer = false
    @Published private(set) var selfHostedWebauthn = false
    /// Duo or WebAuthn: the browser opened; the "Paste the address" field shows.
    @Published private(set) var awaitingPaste = false
    @Published private(set) var error: UserFacingError?
    @Published private(set) var isBusy = false

    /// The account of a resume (`nil`: a new account).
    let resumeAccount: AccountView?

    /// The login finished: the new account's id, or the resumed account's id.
    var onFinished: (String) -> Void = { _ in }

    private let vault: any VaultAPI
    private let openURL: (URL) -> Void
    private var login: (any LoginAPI)?
    /// The server of the current login (a new account), to start over after an error.
    private var serverChoice: ServerChoice?
    private var ssoCancelled = false
    private var closed = false

    init(vault: any VaultAPI, resume: AccountView? = nil, openURL: @escaping (URL) -> Void) {
        self.vault = vault
        self.resumeAccount = resume
        self.openURL = openURL
        screen = .server
        if let resume {
            email = resume.email
            do {
                login = try vault.makeResumeLogin(accountId: resume.id)
                screen = .credentials
            } catch {
                self.error = error
            }
        }
    }

    // MARK: Two-step options

    /// The selected provider takes a typed code (authenticator, e-mail, YubiKey OTP).
    var needsCode: Bool {
        switch selectedProvider {
        case .duo, .organizationDuo, .webAuthn, nil: false
        default: true
        }
    }

    /// The selected provider opens a browser page (Duo, WebAuthn).
    var usesBrowser: Bool { selectedProvider != nil && !needsCode }

    var canResendEmail: Bool { selectedProvider == .email }

    var needsWebauthnConsent: Bool { selectedProvider == .webAuthn && selfHostedWebauthn }

    var canOpenInBrowser: Bool { usesBrowser && (!needsWebauthnConsent || webauthnConsent) && !isBusy }

    // MARK: Steps

    /// The server screen's Continue: makes the login. An `http://` self-hosted address gives
    /// `insecureServerUrl` (the core checks it).
    func continueFromServer() {
        guard screen == .server, resumeAccount == nil else { return }
        let choice: ServerChoice
        switch serverOption {
        case .us: choice = .us
        case .eu: choice = .eu
        case .selfHosted:
            let url = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !url.isEmpty else { return }
            choice = .selfHosted(url: url)
        }
        do {
            login = try vault.makeLogin(server: choice)
            serverChoice = choice
            error = nil
            screen = .credentials
        } catch {
            self.error = error
        }
    }

    /// Back to the server screen (a new account only).
    func backToServer() {
        guard resumeAccount == nil, !isBusy else { return }
        if screen == .waitingForBrowser { cancelBrowserWait() }
        clearSecrets()
        login = nil
        serverChoice = nil
        error = nil
        screen = .server
    }

    /// The credentials screen's Sign In.
    func start() async {
        guard let login, screen == .credentials, !isBusy else { return }
        switch method {
        case .password:
            let email = email.trimmingCharacters(in: .whitespacesAndNewlines)
            let password = password
            self.password = ""
            guard !email.isEmpty, !password.isEmpty else { return }
            await run { try await login.startPassword(email: email, password: password) }
        case .apiKey:
            let clientId = clientId.trimmingCharacters(in: .whitespacesAndNewlines)
            let secret = clientSecret
            clientSecret = ""
            guard !clientId.isEmpty, !secret.isEmpty else { return }
            await run { try await login.startApiKey(clientId: clientId, clientSecret: secret) }
        case .sso:
            await startSso(login)
        }
    }

    private func startSso(_ login: any LoginAPI) async {
        let identifier = ssoIdentifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !identifier.isEmpty else { return }
        let email = email.trimmingCharacters(in: .whitespacesAndNewlines)
        isBusy = true
        error = nil
        ssoCancelled = false
        do {
            let address = try await login.startSso(identifier: identifier, email: email.isEmpty ? nil : email)
            guard !closed, let url = URL(string: address) else { throw UserFacingError.other }
            openURL(url)
            screen = .waitingForBrowser
            let step = try await login.waitSso()
            isBusy = false
            await apply(step)
        } catch {
            isBusy = false
            guard !closed else { return }
            screen = .credentials
            // A cancel by the user shows nothing.
            if !ssoCancelled { self.error = UserFacingError(any: error) }
        }
    }

    /// The Cancel button while the browser is open (SSO).
    func cancelBrowserWait() {
        guard screen == .waitingForBrowser || isBusy else { return }
        ssoCancelled = true
        login?.cancelSso()
    }

    func submitTwoFactor() async {
        guard let login, let provider = selectedProvider, needsCode else { return }
        let token = code.trimmingCharacters(in: .whitespacesAndNewlines)
        code = ""
        guard !token.isEmpty else { return }
        await run { try await login.submitTwoFactor(provider: provider, token: token) }
    }

    /// "Send code again" (e-mail).
    func sendEmailCodeAgain() async {
        guard let login, canResendEmail, !isBusy else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            try await login.sendEmailCode()
            error = nil
        } catch {
            self.error = error
        }
    }

    /// "Open in browser" (Duo, WebAuthn). Self-hosted WebAuthn needs the consent first.
    func openInBrowser() async {
        guard let login, let provider = selectedProvider, canOpenInBrowser else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            let address: String = switch provider {
            case .webAuthn: try await login.webauthnUrl()
            default: try await login.duoUrl(provider: provider)
            }
            guard !closed else { return }
            guard let url = URL(string: address) else { throw UserFacingError.other }
            openURL(url)
            error = nil
            awaitingPaste = true
        } catch {
            self.error = UserFacingError(any: error)
        }
    }

    /// "Paste the address" (Duo, WebAuthn): the address the page returned to.
    func submitPastedAddress() async {
        guard let login, let provider = selectedProvider, usesBrowser else { return }
        let pasted = pastedAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        pastedAddress = ""
        guard !pasted.isEmpty else { return }
        if provider == .webAuthn {
            await run { try await login.submitWebauthnResult(pasted: pasted) }
        } else {
            await run { try await login.submitDuoResult(pasted: pasted) }
        }
    }

    func submitNewDeviceCode() async {
        guard let login, screen == .newDeviceCode else { return }
        let value = code.trimmingCharacters(in: .whitespacesAndNewlines)
        code = ""
        guard !value.isEmpty else { return }
        await run { try await login.submitNewDeviceCode(code: value) }
    }

    func submitMasterPassword() async {
        guard let login, screen == .masterPassword else { return }
        let value = masterPassword
        masterPassword = ""
        guard !value.isEmpty else { return }
        await run { try await login.submitMasterPassword(password: value) }
    }

    /// The window closes: a pending SSO stops, the secrets go, later results are ignored.
    func close() {
        if screen == .waitingForBrowser || isBusy { cancelBrowserWait() }
        closed = true
        clearSecrets()
    }

    // MARK: Internals

    /// Runs one step call; a step goes to `apply`, an error to `error`.
    private func run(_ call: () async throws -> LoginStep) async {
        isBusy = true
        error = nil
        let step: LoginStep
        do {
            step = try await call()
        } catch {
            isBusy = false
            if !closed { self.error = UserFacingError(any: error) }
            return
        }
        isBusy = false
        await apply(step)
    }

    private func apply(_ step: LoginStep) async {
        guard !closed else { return }
        switch step {
        case let .needsTwoFactor(providers, emailSentByServer, selfHostedWebauthn):
            self.providers = providers
            self.emailSentByServer = emailSentByServer
            self.selfHostedWebauthn = selfHostedWebauthn
            if selectedProvider.map({ !providers.contains($0) }) ?? true {
                selectedProvider = providers.first
            }
            awaitingPaste = false
            screen = .twoFactor
        case .needsNewDeviceCode:
            screen = .newDeviceCode
        case .needsMasterPassword:
            screen = .masterPassword
        case .done:
            await finish()
        }
    }

    private func finish() async {
        guard let login else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            let accountId: String
            if let resumeAccount {
                try await vault.resumeSession(accountId: resumeAccount.id, login: login)
                accountId = resumeAccount.id
            } else {
                accountId = try await login.finish()
            }
            guard !closed else { return }
            self.login = nil
            clearSecrets()
            screen = .done
            onFinished(accountId)
        } catch {
            guard !closed else { return }
            self.error = error
            // The core login is used up: start over from the credentials with a new one.
            self.login = nil
            if let resumeAccount {
                self.login = try? vault.makeResumeLogin(accountId: resumeAccount.id)
            } else if let serverChoice {
                self.login = try? vault.makeLogin(server: serverChoice)
            }
            screen = self.login == nil && resumeAccount == nil ? .server : .credentials
        }
    }

    private func clearSecrets() {
        password = ""
        clientSecret = ""
        code = ""
        pastedAddress = ""
        masterPassword = ""
    }
}
