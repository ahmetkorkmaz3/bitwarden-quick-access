import AppKit

/// Touch ID for the master password reprompt (R5). Task 9 provides the real one. A `true`
/// answer means the core has the reprompt grant (the verifier calls `vault.verifyUserKey`).
///
/// Cancellation: `RepromptPrompt.cancel()` cancels the task that runs `verify`. The
/// verifier must observe it (for example `LAContext.invalidate()` in a cancellation
/// handler) and return `false` soon.
protocol BiometricVerifier {
    @MainActor func verify(account: String) async -> Bool
}

extension BiometricVerifier {
    /// The default: no Touch ID, so the master password is asked.
    @MainActor func verify(account: String) async -> Bool { false }
}

/// The verifier until Task 9: it always refuses.
struct NoBiometricVerifier: BiometricVerifier {}

/// How a reprompt ended.
enum RepromptOutcome: Equatable, Sendable {
    /// The core has the grant: the action may call the core again.
    case granted
    /// The user cancelled the password window (Cancel, Esc, a click elsewhere). Show nothing.
    case declined
    /// The app stopped the check (`cancel()`: an account change, a lock, the panel hid). The
    /// action did not happen: the panel shows a fixed message when it is still on screen.
    case interrupted
}

/// Asks the user to confirm a reprompt item.
@MainActor
protocol RepromptPresenting: AnyObject {
    /// True while a Touch ID check runs or the password window is open.
    var isOpen: Bool { get }
    func confirm(accountId: String) async -> RepromptOutcome
    /// Closes an open prompt (the panel hides, an account locks). The open `confirm` returns
    /// `.interrupted`.
    func cancel()
}

/// The master password reprompt: Touch ID first when `Settings.touchIDEnabled`, then the
/// master password (`askPassword`, which checks it with `vault.verifyPassword`). A failed or
/// cancelled Touch ID dialog (the user or the system) goes on to the password. The user's
/// Cancel in the password window gives `.declined`. `cancel()` (the app) stops a running
/// Touch ID check or closes the password window and gives `.interrupted`.
@MainActor
final class RepromptPrompt: RepromptPresenting {
    private let settings: @MainActor () -> Settings
    private let biometric: any BiometricVerifier
    private let askPassword: @MainActor (String) async -> Bool
    private let cancelPassword: @MainActor () -> Void
    private let isPasswordOpen: @MainActor () -> Bool
    private let onBiometricEnd: @MainActor () -> Void
    private var biometricTask: Task<Bool, Never>?
    /// `cancel()` closed the password window (not the user).
    private var interrupted = false

    /// - `onBiometricEnd`: a Touch ID check gave the grant. The system Touch ID dialog had
    ///   the keyboard: the panel takes it back (I-1).
    init(
        settings: @escaping @MainActor () -> Settings,
        biometric: any BiometricVerifier = NoBiometricVerifier(),
        askPassword: @escaping @MainActor (String) async -> Bool,
        cancelPassword: @escaping @MainActor () -> Void = {},
        isPasswordOpen: @escaping @MainActor () -> Bool = { false },
        onBiometricEnd: @escaping @MainActor () -> Void = {}
    ) {
        self.isPasswordOpen = isPasswordOpen
        self.onBiometricEnd = onBiometricEnd
        self.settings = settings
        self.biometric = biometric
        self.askPassword = askPassword
        self.cancelPassword = cancelPassword
    }

    var isOpen: Bool { biometricTask != nil || isPasswordOpen() }

    func confirm(accountId: String) async -> RepromptOutcome {
        if settings().touchIDEnabled {
            biometricTask?.cancel()
            let biometric = self.biometric
            let task = Task { @MainActor in await biometric.verify(account: accountId) }
            biometricTask = task
            let verified = await task.value
            if biometricTask == task { biometricTask = nil }
            // `cancel()` ran during the check: stop, do not ask for the password.
            if task.isCancelled { return .interrupted }
            if verified {
                onBiometricEnd()
                return .granted
            }
            // Touch ID failed, or the user or the system cancelled the dialog: the master
            // password is asked.
        }
        interrupted = false
        if await askPassword(accountId) { return .granted }
        return interrupted ? .interrupted : .declined
    }

    func cancel() {
        if isOpen { interrupted = true }
        biometricTask?.cancel()
        biometricTask = nil
        cancelPassword()
    }
}

/// The master password window of the reprompt. It is a child window of the search panel,
/// so the panel stays while it is open (the panel's resign-key check sees an own key
/// window). It is a non-activating panel: it takes the keyboard without activating the app.
///
/// - OK checks the password with `verify` (nil: right). A wrong password shows the fixed
///   message and the window stays.
/// - Cancel, Esc and a loss of the keyboard close it: `ask` returns false.
/// - `onClose` tells the panel why the window closed (R11): `lostKey` true when another
///   window took the keyboard.
/// - The password is never logged. The field is emptied after each try.
/// - A cancel during a running password check closes the window and `ask` returns false at
///   once. The check itself is not stopped: when the password was right, the core still
///   records the grant. That is harmless: the user did type the right password, and the
///   grant only lets a later action skip the prompt for a few minutes.
@MainActor
final class RepromptWindowController {
    var onClose: (_ lostKey: Bool) -> Void = { _ in }

    private var window: RepromptWindow?
    private weak var parent: NSWindow?
    private var continuation: CheckedContinuation<Bool, Never>?

    var isOpen: Bool { window != nil }

    func ask(
        email: String, parent: NSWindow?,
        verify: @escaping @MainActor (String) async -> UserFacingError?
    ) async -> Bool {
        cancel()
        return await withCheckedContinuation { continuation in
            self.continuation = continuation
            let window = RepromptWindow(email: email)
            self.window = window
            self.parent = parent
            window.onSubmit = { [weak self, weak window] password in
                guard let self, let window else { return }
                self.submit(password, in: window, verify: verify)
            }
            window.onCancel = { [weak self] in self?.finish(granted: false, lostKey: false) }
            window.onLostKey = { [weak self] in self?.finish(granted: false, lostKey: true) }
            if let parent {
                let frame = parent.frame
                window.setFrameOrigin(NSPoint(
                    x: (frame.midX - window.frame.width / 2).rounded(),
                    y: (frame.midY - window.frame.height / 2).rounded()))
                parent.addChildWindow(window, ordered: .above)
            } else {
                window.center()
            }
            window.present()
        }
    }

    /// Closes the window without a callback (the panel hides or an account locks).
    func cancel() {
        finish(granted: false, lostKey: nil)
    }

    private func submit(
        _ password: String, in window: RepromptWindow,
        verify: @escaping @MainActor (String) async -> UserFacingError?
    ) {
        guard !password.isEmpty else { return }
        window.setBusy(true)
        Task { @MainActor [weak self] in
            let error = await verify(password)
            guard let self, self.window === window else { return }
            if let error {
                window.showError(error.message)
                window.setBusy(false)
            } else {
                self.finish(granted: true, lostKey: false)
            }
        }
    }

    /// `lostKey` nil: no `onClose` call.
    private func finish(granted: Bool, lostKey: Bool?) {
        guard let window else { return }
        self.window = nil
        // A dismiss gives the panel the keyboard before the window closes (no moment without
        // a key window). The window's resign-key callback finds `window` nil.
        if lostKey == false { onClose(false) }
        parent?.removeChildWindow(window)
        window.teardown()
        continuation?.resume(returning: granted)
        continuation = nil
        if lostKey == true { onClose(true) }
    }
}

/// The window of `RepromptWindowController`.
@MainActor
final class RepromptWindow: NSPanel {
    var onSubmit: (String) -> Void = { _ in }
    var onCancel: () -> Void = {}
    var onLostKey: () -> Void = {}

    private let passwordField = NSSecureTextField()
    private let errorLabel = NSTextField(labelWithString: "")
    private let okButton = NSButton()
    private let cancelButton = NSButton()
    private var isTornDown = false

    init(email: String) {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 360, height: 170),
            styleMask: [.titled, .nonactivatingPanel],
            backing: .buffered, defer: false)
        title = String(localized: "Master password required")
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isFloatingPanel = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        setAccessibilityLabel(String(localized: "Master password required"))

        let message = NSTextField(wrappingLabelWithString: UserFacingError.repromptRequired.message)
        // The account's email is user data: shown as it is, never logged.
        let account = NSTextField(labelWithString: email)
        account.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        account.textColor = .secondaryLabelColor
        account.lineBreakMode = .byTruncatingMiddle

        passwordField.placeholderString = String(localized: "Master password")
        passwordField.setAccessibilityLabel(String(localized: "Master password"))

        errorLabel.textColor = NSColor(named: "Danger") ?? .systemRed
        errorLabel.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        errorLabel.isHidden = true

        okButton.title = String(localized: "Continue")
        okButton.bezelStyle = .push
        okButton.keyEquivalent = "\r"
        okButton.target = self
        okButton.action = #selector(submit)
        cancelButton.title = String(localized: "Cancel")
        cancelButton.bezelStyle = .push
        cancelButton.keyEquivalent = "\u{1b}"
        cancelButton.target = self
        cancelButton.action = #selector(cancel)

        let buttons = NSStackView(views: [cancelButton, okButton])
        buttons.orientation = .horizontal
        let stack = NSStackView(views: [message, account, passwordField, errorLabel, buttons])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 8
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 16, bottom: 16, right: 16)
        stack.translatesAutoresizingMaskIntoConstraints = false
        let content = NSView()
        content.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            stack.topAnchor.constraint(equalTo: content.topAnchor),
            stack.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            passwordField.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -32),
            message.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -32),
            buttons.trailingAnchor.constraint(equalTo: stack.trailingAnchor, constant: -16),
        ])
        contentView = content
        setContentSize(content.fittingSize)
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    func present() {
        makeKeyAndOrderFront(nil)
        makeFirstResponder(passwordField)
    }

    override func resignKey() {
        super.resignKey()
        if !isTornDown { onLostKey() }
    }

    override func cancelOperation(_ sender: Any?) {
        cancel()
    }

    @objc private func submit() {
        let password = passwordField.stringValue
        passwordField.stringValue = ""
        errorLabel.isHidden = true
        onSubmit(password)
    }

    @objc private func cancel() {
        onCancel()
    }

    func setBusy(_ busy: Bool) {
        okButton.isEnabled = !busy
        passwordField.isEnabled = !busy
        if !busy { makeFirstResponder(passwordField) }
    }

    func showError(_ message: String) {
        errorLabel.stringValue = message
        errorLabel.isHidden = false
        NSAccessibility.post(
            element: errorLabel, notification: .announcementRequested,
            userInfo: [.announcement: message])
    }

    /// Closes the window. No callback runs after this.
    func teardown() {
        isTornDown = true
        passwordField.stringValue = ""
        orderOut(nil)
        close()
    }
}
