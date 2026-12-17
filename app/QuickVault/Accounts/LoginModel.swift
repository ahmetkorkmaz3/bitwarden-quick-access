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
/// - Lock races (R19): `finish` reads `AppState.lockGeneration` before its await. A lock
///   during it, or a closed window, stops the flow (no `onFinished`); the account list is
///   read again in every case, because the core may have added the account (locked).
/// - Locked after the login (R20): when the account is locked at the end (a lock event
///   raced the login), the window shows "Signed in. Unlock to continue." and
///   `onNeedsUnlock` opens the unlock window, instead of `onFinished` (no Touch ID
///   enrollment). A resume that the core refuses with `locked` opens the unlock window too.
/// - A login the core ended (the round cap) cannot go on: `needsRestart` offers "Start
///   again" with a new login.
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
        /// The resume login could not be made: the error and a Close button.
        case unavailable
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
    @Published var awaitingPaste = false
    @Published var error: UserFacingError?
    @Published var isBusy = false
    /// The core ended the login (for example after too many two-step rounds). Only "Start
    /// again" goes on.
    @Published private(set) var needsRestart = false

    /// The fixed message of `needsRestart`.
    static var restartMessage: String { String(localized: "Too many attempts. Start again.") }

    /// The account of a resume (`nil`: a new account).
    let resumeAccount: AccountView?

    /// The login finished: the new account's id, or the resumed account's id.
    var onFinished: (String) -> Void = { _ in }
    /// The Close button (`unavailable`).
    var onClose: () -> Void = {}
    /// The account is locked after the login (R20): open the unlock window for it.
    var onNeedsUnlock: (AccountView) -> Void = { _ in }

    /// The login worked, but the account is locked now (R20).
    @Published private(set) var signedInLocked = false
    static var signedInLockedMessage: String { String(localized: "Signed in. Unlock to continue.") }

    private let appState: AppState
    private var vault: any VaultAPI { appState.vault }
    /// Internal for the two-step extension only.
    let openURL: (URL) -> Void
    /// The current core login. Internal for the two-step extension only.
    var login: (any LoginAPI)?
    /// The server of the current login (a new account), to start over after an error.
    private var serverChoice: ServerChoice?
    private var ssoCancelled = false
    /// The window closed: later results are ignored. Internal for the extension only.
    private(set) var closed = false

    init(appState: AppState, resume: AccountView? = nil, openURL: @escaping (URL) -> Void) {
        self.appState = appState
        self.resumeAccount = resume
        self.openURL = openURL
        screen = .server
        if let resume {
            email = resume.email
            do {
                login = try appState.vault.makeResumeLogin(accountId: resume.id)
                screen = .credentials
            } catch {
                self.error = error
                screen = .unavailable
            }
        }
    }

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

    /// "Start again" after the core ended the login: a new login on the same server (in
    /// resume mode a new one for the account), back to the credentials.
    func startAgain() {
        guard needsRestart || login == nil, !isBusy else { return }
        clearSecrets()
        needsRestart = false
        error = nil
        providers = []
        selectedProvider = nil
        awaitingPaste = false
        webauthnConsent = false
        do {
            if let resumeAccount {
                login = try vault.makeResumeLogin(accountId: resumeAccount.id)
            } else if let serverChoice {
                login = try vault.makeLogin(server: serverChoice)
            } else {
                login = nil
                screen = .server
                return
            }
            screen = .credentials
        } catch {
            login = nil
            self.error = error
            screen = resumeAccount == nil ? .server : .unavailable
        }
    }

    /// The Close button of `unavailable`.
    func requestClose() {
        onClose()
    }

    /// The window closes: a pending SSO stops, the secrets go, later results are ignored.
    func close() {
        if screen == .waitingForBrowser || isBusy { cancelBrowserWait() }
        closed = true
        clearSecrets()
    }

    // MARK: Internals

    /// Runs one step call; a step goes to `apply`, an error to `error`.
    func run(_ call: () async throws -> LoginStep) async {
        isBusy = true
        error = nil
        let step: LoginStep
        do {
            step = try await call()
        } catch {
            let error = UserFacingError(any: error)
            // An unexpected error after the start may mean the core ended the login.
            var ended = false
            if error == .other, screen != .credentials { ended = await loginEnded() }
            isBusy = false
            guard !closed else { return }
            if ended {
                login = nil
                needsRestart = true
                self.error = nil
            } else {
                self.error = error
            }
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

    /// True when the login has no step any more (the core ended it).
    private func loginEnded() async -> Bool {
        guard let login else { return true }
        return await login.step() == nil
    }

    private func finish() async {
        guard let login else { return }
        isBusy = true
        defer { isBusy = false }
        let generation = appState.lockGeneration
        do {
            let accountId: String
            if let resumeAccount {
                try await vault.resumeSession(accountId: resumeAccount.id, login: login)
                accountId = resumeAccount.id
            } else {
                accountId = try await login.finish()
            }
            // The core added (or resumed) the account: read the list in every case.
            appState.refreshAccounts()
            self.login = nil
            guard !closed else { return }
            let account = appState.accounts.first { $0.id == accountId }
            // The refreshed flag decides (R20). Without the account in the list, a lock
            // since the start does (R19).
            let lockedNow = account.map { !$0.unlocked } ?? (appState.lockGeneration != generation)
            guard !lockedNow else {
                // A lock came during the login: the core added (or kept) the account
                // locked. No Touch ID enrollment, no panel: the unlock window opens (R20).
                clearSecrets()
                // A resume took the new session: the "Sign in again" warning goes.
                if resumeAccount != nil { appState.clearAccountWarnings(accountId) }
                error = account == nil ? .locked : nil
                signedInLocked = account != nil
                screen = .done
                if let account { onNeedsUnlock(account) }
                return
            }
            clearSecrets()
            screen = .done
            onFinished(accountId)
        } catch {
            appState.refreshAccounts()
            guard !closed else { return }
            if let resumeAccount, error == .locked {
                // The core refused the new session because the account is locked: no dead
                // end, the unlock window opens for it (R20).
                clearSecrets()
                self.error = error
                self.login = nil
                screen = .unavailable
                onNeedsUnlock(appState.accounts.first { $0.id == resumeAccount.id } ?? resumeAccount)
                return
            }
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
