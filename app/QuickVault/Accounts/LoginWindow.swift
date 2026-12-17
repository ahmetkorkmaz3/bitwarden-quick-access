import QuickVaultCore
import SwiftUI

/// The login window's content: one screen per `LoginModel.Screen`.
struct LoginView: View {
    @ObservedObject var model: LoginModel

    var body: some View {
        VStack(spacing: 0) {
            HeroHeader(
                title: model.resumeAccount == nil
                    ? String(localized: "Sign in to Bitwarden")
                    : String(localized: "Sign in again"),
                subtitle: model.stepIndex.map { String(localized: "Step \($0.current) of \($0.total)") }
                    ?? model.resumeAccount?.email,
                step: model.stepIndex)
            form
        }
        .frame(width: 400)
        .background(Theme.surface)
        .disabled(model.isBusy && model.screen != .waitingForBrowser)
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 14) {
            content
            if model.needsRestart {
                Label(LoginModel.restartMessage, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(Theme.danger)
                    .accessibilityLabel(LoginModel.restartMessage)
                HStack {
                    Spacer()
                    Button("Start again", action: model.startAgain)
                        .keyboardShortcut(.defaultAction)
                        .buttonStyle(PrimaryButtonStyle())
                }
            }
            if let error = model.error {
                Label(error.message, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(Theme.danger)
                    .accessibilityLabel(error.message)
            }
        }
        .padding(Theme.Space.xxl)
        .tint(Theme.brand)
    }

    @ViewBuilder
    private var content: some View {
        // An ended login shows only the message and "Start again".
        if !model.needsRestart { screenContent }
    }

    @ViewBuilder
    private var screenContent: some View {
        switch model.screen {
        case .server: serverScreen
        case .credentials: credentialsScreen
        case .waitingForBrowser: waitingScreen
        case .twoFactor: twoFactorScreen
        case .newDeviceCode: newDeviceScreen
        case .masterPassword: masterPasswordScreen
        case .done:
            if model.signedInLocked {
                Text(LoginModel.signedInLockedMessage)
            } else if model.error == nil {
                Text("Signed in.")
            }
        case .unavailable:
            HStack {
                Spacer()
                Button("Close", action: model.requestClose)
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    // MARK: Server

    private var serverScreen: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Choose your server").font(.headline)
            Picker("Server", selection: $model.serverOption) {
                Text("bitwarden.com (US)").tag(LoginModel.ServerOption.us)
                Text("bitwarden.eu (EU)").tag(LoginModel.ServerOption.eu)
                Text("Self-hosted").tag(LoginModel.ServerOption.selfHosted)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .accessibilityLabel(Text("Server"))
            if model.serverOption == .selfHosted {
                TextField("https://vault.example.com", text: $model.serverURL)
                    .textContentType(.URL)
                    .accessibilityLabel(Text("Server address"))
                    .onSubmit(model.continueFromServer)
            }
            HStack {
                Spacer()
                Button("Continue", action: model.continueFromServer)
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    // MARK: Credentials

    private var credentialsScreen: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let account = model.resumeAccount {
                Text("Sign in again to \(account.email)").font(.headline)
            } else {
                Text("Sign in").font(.headline)
            }
            Picker("Method", selection: $model.method) {
                Text("Password").tag(LoginModel.Method.password)
                Text("API key").tag(LoginModel.Method.apiKey)
                Text("SSO").tag(LoginModel.Method.sso)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .accessibilityLabel(Text("Sign-in method"))
            switch model.method {
            case .password:
                TextField("E-mail", text: $model.email)
                    .textContentType(.username)
                    .disabled(model.resumeAccount != nil)
                SecureField("Master password", text: $model.password)
                    .textContentType(.password)
                    .onSubmit(start)
            case .apiKey:
                TextField("client_id", text: $model.clientId)
                    .accessibilityLabel(Text("Client ID"))
                SecureField("client_secret", text: $model.clientSecret)
                    .accessibilityLabel(Text("Client secret"))
                    .onSubmit(start)
            case .sso:
                TextField("Organization identifier", text: $model.ssoIdentifier)
                    .onSubmit(start)
                TextField("E-mail (optional)", text: $model.email)
                    .textContentType(.username)
            }
            HStack {
                if model.resumeAccount == nil {
                    Button("Back", action: model.backToServer)
                }
                Spacer()
                if model.isBusy { ProgressView().controlSize(.small) }
                Button("Sign In", action: start)
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    private var waitingScreen: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Waiting for the browser…")
            }
            .accessibilityElement(children: .combine)
            Text("Finish the sign-in in your browser, then come back here.")
                .foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("Cancel", action: model.cancelBrowserWait)
                    .keyboardShortcut(.cancelAction)
            }
        }
    }

    // MARK: Two-step login

    private var twoFactorScreen: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Two-step login").font(.headline)
            if model.providers.count > 1 {
                Picker("Method", selection: $model.selectedProvider) {
                    ForEach(model.providers, id: \.self) { provider in
                        Text(Self.name(of: provider)).tag(Optional(provider))
                    }
                }
                .accessibilityLabel(Text("Two-step login method"))
            } else if let provider = model.selectedProvider {
                Text(Self.name(of: provider)).foregroundStyle(.secondary)
            }
            if model.needsCode {
                codeEntry
            } else if model.usesBrowser {
                browserEntry
            }
        }
    }

    private var codeEntry: some View {
        VStack(alignment: .leading, spacing: 10) {
            if model.selectedProvider == .email, model.emailSentByServer {
                Text("A code was sent to your e-mail.").foregroundStyle(.secondary)
            }
            TextField("Code", text: $model.code)
                .textContentType(.oneTimeCode)
                .onSubmit { run(model.submitTwoFactor) }
            HStack {
                if model.canResendEmail {
                    Button("Send code again") { run(model.sendEmailCodeAgain) }
                }
                Spacer()
                Button("Continue") { run(model.submitTwoFactor) }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    private var browserEntry: some View {
        VStack(alignment: .leading, spacing: 10) {
            if model.needsWebauthnConsent {
                Toggle(isOn: $model.webauthnConsent) {
                    Text("I understand that the security key result passes through bitwarden.com.")
                }
                .toggleStyle(.checkbox)
            }
            Button("Open in browser") { run(model.openInBrowser) }
                .disabled(!model.canOpenInBrowser)
            if model.awaitingPaste {
                Text("When the page shows an address, copy it and paste it here.")
                    .foregroundStyle(.secondary)
                // A secure field: the address holds a code.
                SecureField("Paste the address", text: $model.pastedAddress)
                    .onSubmit { run(model.submitPastedAddress) }
                HStack {
                    Spacer()
                    Button("Continue") { run(model.submitPastedAddress) }
                        .keyboardShortcut(.defaultAction)
                        .buttonStyle(PrimaryButtonStyle())
                }
            }
        }
    }

    private var newDeviceScreen: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("New device").font(.headline)
            Text("Enter the code that was sent to your e-mail.").foregroundStyle(.secondary)
            TextField("Code", text: $model.code)
                .textContentType(.oneTimeCode)
                .onSubmit { run(model.submitNewDeviceCode) }
            HStack {
                Spacer()
                Button("Continue") { run(model.submitNewDeviceCode) }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    private var masterPasswordScreen: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Enter your master password to decrypt your vault.").font(.headline)
            SecureField("Master password", text: $model.masterPassword)
                .textContentType(.password)
                .onSubmit { run(model.submitMasterPassword) }
            HStack {
                Spacer()
                Button("Continue") { run(model.submitMasterPassword) }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    // MARK: Helpers

    private func start() { run(model.start) }

    private func run(_ action: @escaping @MainActor () async -> Void) {
        Task { @MainActor in await action() }
    }

    static func name(of provider: TwoFactorProvider) -> String {
        switch provider {
        case .authenticator: String(localized: "Authenticator app")
        case .email: String(localized: "E-mail")
        case .duo: String(localized: "Duo")
        case .organizationDuo: String(localized: "Duo (organization)")
        case .yubiKey: String(localized: "YubiKey OTP")
        case .webAuthn: String(localized: "Security key (WebAuthn)")
        case .other: String(localized: "Other method")
        }
    }
}
