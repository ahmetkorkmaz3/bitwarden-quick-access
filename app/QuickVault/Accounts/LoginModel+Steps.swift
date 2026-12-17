/// The step of the password login, for the header of the login window (Plan 6).
extension LoginModel {
    /// "Step `current` of `total`": the server is step 1, the e-mail and password step 2, a
    /// two-step login step 3. The total is 3 only once the server asks for the two-step
    /// login. `nil` off the password path (API key, SSO, a resumed login) and at the end.
    var stepIndex: (current: Int, total: Int)? {
        guard resumeAccount == nil, method == .password else { return nil }
        switch screen {
        case .server: return (1, 2)
        case .credentials: return (2, 2)
        case .twoFactor, .newDeviceCode: return (3, 3)
        case .waitingForBrowser, .masterPassword, .done, .unavailable: return nil
        }
    }
}
