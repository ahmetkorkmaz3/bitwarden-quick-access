import Foundation
import QuickVaultCore

/// The two-step screen of `LoginModel`: the code providers, "Send code again", and the
/// browser providers (Duo, WebAuthn) with "Paste the address".
extension LoginModel {
    // MARK: Options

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

    // MARK: Actions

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
}
