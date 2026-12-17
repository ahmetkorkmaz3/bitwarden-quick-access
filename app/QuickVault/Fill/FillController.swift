import AppKit
import QuickVaultCore

/// Reads the pid of the frontmost app (safety check 1).
@MainActor
protocol FrontmostReading {
    func frontmostPid() -> pid_t?
}

/// The `FrontmostReading` of the app: `NSWorkspace`.
@MainActor
final class SystemFrontmost: FrontmostReading {
    init() {}

    func frontmostPid() -> pid_t? {
        NSWorkspace.shared.frontmostApplication?.processIdentifier
    }
}

/// How a fill ended.
enum FillOutcome: Equatable, Sendable {
    /// Every step was sent.
    case filled
    /// The user said no (reprompt, site prompt), or nothing could be filled. A message, if
    /// one is needed, is already in the panel.
    case cancelled
    /// The fill stopped. `error` has the message for the user.
    case stopped(FillError)
}

/// Fills a login into the app the panel opened over (spec 7.4).
///
/// `fill` runs these steps in this order. Each one can end the fill:
/// 1. No Accessibility permission: the system prompt shows (once per run of the app) and the
///    fill stops with `.notTrusted`. The panel stays open.
/// 2. A reprompt item asks for the master password (`ItemActions.withReprompt`).
/// 3. Safety check 2: in a browser (`.other` too) the tab URL is read again now. When
///    `pageMatches` is not `.matches`, or the URL cannot be read, the user confirms the site
///    (`FillConfirming`). After a yes the URL is read once more: when its host is not the
///    host the prompt showed and the page does not match, the fill stops (`.targetChanged`).
/// 4. The values are read with `reveal(..., purpose: .fill)` (the TOTP code with `totp`).
/// 5. The panel hides. Safety check 1: for at most `frontWait` the front app is read every
///    `frontPollInterval`. When the target's pid does not come to the front (or the panel
///    still has the keyboard), nothing is sent: `.targetChanged`. In the same poll the fill
///    waits, for at most `modifierWait`, until no modifier key is down (`.modifierHeld`).
/// 6. The focused field is read. In a browser a field that cannot be read stops the fill
///    (`.focusUnknown`). `FillPlan` makes the steps and `runFill` sends them. There is no
///    suspension point between the last poll of step 5 and the first event.
/// 7. The values are dropped, the use is recorded and, when the setting is on and the item
///    has TOTP, the code is copied (the clipboard clears it later).
///
/// A `.stopped` fill shows its message: in the panel's notice row when the panel is on
/// screen (`.notTrusted` with an "Open System Settings" button), else in the HUD at the
/// screen's center. Values, URLs and item data are never logged.
@MainActor
final class FillController {
    /// The longest wait for the target app to be front after the panel hid.
    static let frontWait: Duration = .milliseconds(500)
    static let frontPollInterval: Duration = .milliseconds(10)
    /// The longest wait for the modifier keys of the shortcut to be released.
    static let modifierWait: Duration = .seconds(1)

    private let appState: AppState
    private let actions: ItemActions
    private let model: SearchModel
    private let clipboard: Clipboard
    private let driver: any FillDriving
    private let accessibility: any AccessibilityChecking
    private let contextReader: any ContextReading
    private let confirmer: any FillConfirming
    private let frontmost: any FrontmostReading
    private let hidePanel: @MainActor () -> Void
    private let isPanelVisible: @MainActor () -> Bool
    private let showMessage: @MainActor (String) -> Void
    private let sleep: @MainActor (Duration) async -> Void
    /// True while the panel has the keyboard. A fill waits until it does not.
    var isPanelKey: @MainActor () -> Bool = { false }

    /// The system permission prompt showed in this run of the app.
    private var permissionPrompted = false
    /// A fill runs: a second one is dropped.
    private var isRunning = false

    /// - `hidePanel`: hides the search panel (step 5).
    /// - `showMessage`: the HUD at the screen's center, for a message after the panel hid.
    /// - `sleep`: the wait between two reads of the front app. The tests return at once.
    init(
        appState: AppState, actions: ItemActions, model: SearchModel, clipboard: Clipboard,
        driver: any FillDriving, accessibility: any AccessibilityChecking,
        contextReader: any ContextReading, confirmer: any FillConfirming,
        frontmost: any FrontmostReading,
        hidePanel: @escaping @MainActor () -> Void,
        isPanelVisible: @escaping @MainActor () -> Bool,
        showMessage: @escaping @MainActor (String) -> Void,
        sleep: @escaping @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    ) {
        self.appState = appState
        self.actions = actions
        self.model = model
        self.clipboard = clipboard
        self.driver = driver
        self.accessibility = accessibility
        self.contextReader = contextReader
        self.confirmer = confirmer
        self.frontmost = frontmost
        self.hidePanel = hidePanel
        self.isPanelVisible = isPanelVisible
        self.showMessage = showMessage
        self.sleep = sleep
    }

    private var vault: any VaultAPI { appState.vault }

    /// Starts a fill in a task (the panel's `onFill` hook).
    func start(_ item: ItemRef, mode: FillMode, target: FillTarget) {
        Task { @MainActor [weak self] in
            await self?.fill(item, mode: mode, target: target)
        }
    }

    /// Fills `item` into `target` and shows the message of a stopped fill. A fill that
    /// starts while another runs is dropped (`.cancelled`).
    @discardableResult
    func fill(_ item: ItemRef, mode: FillMode, target: FillTarget) async -> FillOutcome {
        guard !isRunning else { return .cancelled }
        isRunning = true
        defer { isRunning = false }
        let perf = Perf.begin("FillTotal")
        let outcome = await perform(item, mode: mode, target: target)
        report(outcome)
        // Only a completed fill is timed.
        if case .filled = outcome { Perf.end(perf) }
        return outcome
    }

    private func perform(_ item: ItemRef, mode: FillMode, target: FillTarget) async -> FillOutcome {
        // 1. Accessibility.
        guard accessibility.isTrusted else {
            if !permissionPrompted {
                permissionPrompted = true
                accessibility.requestPrompt()
            }
            return .stopped(.notTrusted)
        }
        let detail: ItemDetail
        do {
            detail = try vault.item(item)
        } catch {
            model.showNotice(error.message)
            return .cancelled
        }
        let row = detail.row
        // Only logins fill (spec 2.5). The code fill needs TOTP.
        guard row.kind == .login, mode != .totp || row.hasTotp else { return .cancelled }
        let hasUsername = detail.fields.contains { $0.field == .username }

        // 2. Reprompt. The core has no check without a read: the probe reads one value for the
        // fill and drops it at once. The grant then covers step 4.
        if row.reprompt {
            let granted = await actions.withReprompt(item) { [vault] () throws(UserFacingError) -> Bool in
                switch mode {
                case .totp: _ = try vault.totp(item)
                case .login, .loginAndSubmit: _ = try vault.reveal(item, field: .password, purpose: .fill)
                }
                return true
            }
            guard granted == true else { return .cancelled }
        }

        // 3. Safety check 2: the page, read again now.
        if target.browser != nil {
            switch await checkPage(item, target: target) {
            case .confirmed: break
            case .declined: return .cancelled
            case .changed: return .stopped(.targetChanged)
            }
        }
        // The user closed the panel meanwhile (Esc, a click in another app): no fill.
        guard isPanelVisible() else { return .cancelled }

        // 4. The values.
        guard var values = await actions.withReprompt(item, { [vault] () throws(UserFacingError) in
            try Self.readValues(item, mode: mode, hasUsername: hasUsername, vault: vault)
        }) else { return .cancelled }
        // Every early return below drops the values too.
        defer { values = [:] }

        // 5. Safety check 1: the target app is front again.
        hidePanel()
        if let error = await waitForTarget(target.pid) { return .stopped(error) }

        // 6. The steps. No `await` from here to the last event.
        let focused = driver.focusedField(pid: target.pid, browser: target.browser)
        // A web page's field that cannot be read may be a password field: username, Tab,
        // password would put the password into the next control.
        if target.browser != nil, focused == .unknown { return .stopped(.focusUnknown) }
        guard let steps = FillPlan.steps(mode: mode, focused: focused, hasUsername: hasUsername) else {
            return .stopped(.needsPasswordField)
        }
        do {
            try runFill(
                steps: steps, values: values, pid: target.pid, browser: target.browser != nil,
                driver: driver)
        } catch {
            values = [:]
            return .stopped(error)
        }

        // 7. Drop the values, record the use, copy the code.
        values = [:]
        try? vault.recordUse(item)
        if mode != .totp, row.hasTotp, appState.settings.copyTOTPAfterFill,
           let code = try? vault.totp(item).code {
            clipboard.copy(code, clearAfter: .seconds(appState.settings.clipboardSeconds))
        }
        return .filled
    }

    /// The values of the steps of `mode`, read for the fill.
    private static func readValues(
        _ item: ItemRef, mode: FillMode, hasUsername: Bool, vault: any VaultAPI
    ) throws(UserFacingError) -> [FieldKey: String] {
        switch mode {
        case .totp:
            return [.totp: try vault.totp(item).code]
        case .login, .loginAndSubmit:
            var values: [FieldKey: String] = [:]
            if hasUsername {
                values[.username] = try vault.reveal(item, field: .username, purpose: .fill)
            }
            values[.password] = try vault.reveal(item, field: .password, purpose: .fill)
            return values
        }
    }

    /// The result of safety check 2.
    private enum PageCheck {
        /// The page matches, or the user confirmed it and it did not change.
        case confirmed
        /// The user said no, or the match could not be read (the notice says why).
        case declined
        /// The page changed while the prompt was open.
        case changed
    }

    /// Safety check 2. The page read now matches the item, or the user confirms the site.
    /// The prompt names the host of the page read now, or none when it was not read. The
    /// user takes seconds to answer and the page keeps running: after a yes the URL is read
    /// again, and the fill goes on only when the host is the host the prompt showed (no
    /// host both times for "unknown site"), or when the new page matches.
    private func checkPage(_ item: ItemRef, target: FillTarget) async -> PageCheck {
        let url = await contextReader.pageURL(for: target)
        if let url {
            let match: PageMatch
            do {
                match = try vault.pageMatches(item, pageURL: url.absoluteString)
            } catch {
                model.showNotice(error.message)
                return .declined
            }
            if match == .matches { return .confirmed }
        }
        let host = Self.host(of: url)
        guard await confirmer.confirm(host: host) else { return .declined }

        let now = await contextReader.pageURL(for: target)
        if Self.host(of: now) == host { return .confirmed }
        // A page that cannot be matched (an error too) counts as a changed page.
        if let now, (try? vault.pageMatches(item, pageURL: now.absoluteString)) == .matches {
            return .confirmed
        }
        return .changed
    }

    /// The host of `url`, or `nil` when there is no URL or no host.
    private static func host(of url: URL?) -> String? {
        url?.host(percentEncoded: false).flatMap { $0.isEmpty ? nil : $0 }
    }

    /// Safety check 1 and the key release, in one poll every `frontPollInterval`:
    /// - `pid` must be the front app and the panel must not have the keyboard, within
    ///   `frontWait`, else `.targetChanged`.
    /// - No modifier key may be down, within `modifierWait`, else `.modifierHeld`.
    /// `nil` when both hold in the same poll.
    private func waitForTarget(_ pid: pid_t) async -> FillError? {
        let frontAttempts = Int(Self.frontWait / Self.frontPollInterval)
        let attempts = Int(Self.modifierWait / Self.frontPollInterval)
        for attempt in 0...attempts {
            let front = frontmost.frontmostPid() == pid && !isPanelKey()
            if front, !driver.modifiersHeld { return nil }
            if !front, attempt >= frontAttempts { return .targetChanged }
            if attempt == attempts { return front ? .modifierHeld : .targetChanged }
            await sleep(Self.frontPollInterval)
        }
        return .targetChanged
    }

    private func report(_ outcome: FillOutcome) {
        guard case .stopped(let error) = outcome else { return }
        guard isPanelVisible() else {
            showMessage(error.message)
            return
        }
        var action: NoticeAction?
        if error == .notTrusted {
            action = NoticeAction(title: String(localized: "Open System Settings")) { [accessibility] in
                accessibility.openSettings()
            }
        }
        model.showNotice(error.message, action: action)
    }
}
