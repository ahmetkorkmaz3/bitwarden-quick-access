import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

/// An `AccessibilityChecking` for the tests: a settable permission, and counted calls.
@MainActor
final class FakeAccessibility: AccessibilityChecking {
    var isTrusted = true
    private(set) var promptCalls = 0
    private(set) var openSettingsCalls = 0

    func requestPrompt() { promptCalls += 1 }
    func openSettings() { openSettingsCalls += 1 }
}

/// A `FillConfirming` for the tests: a fixed answer, and the hosts it was asked about.
@MainActor
final class FakeFillConfirm: FillConfirming {
    var answer = false
    private(set) var hosts: [String?] = []

    func confirm(host: String?) async -> Bool {
        hosts.append(host)
        return answer
    }
}

/// A `FrontmostReading` for the tests: gives `sequence` in order, then `fallback`.
@MainActor
final class FakeFrontmost: FrontmostReading {
    var sequence: [pid_t?] = []
    var fallback: pid_t?
    private(set) var calls = 0

    init(fallback: pid_t?) { self.fallback = fallback }

    func frontmostPid() -> pid_t? {
        calls += 1
        return sequence.isEmpty ? fallback : sequence.removeFirst()
    }
}

/// The fill flow with fakes: no test sends a key, opens a window or uses the general
/// pasteboard, and no test waits for real time.
@MainActor
final class FillControllerTests: XCTestCase {
    private static let safari = FillTarget(
        pid: 4242, bundleId: "com.apple.Safari", appName: "Safari", browser: .safari)
    private static let nativeApp = FillTarget(
        pid: 777, bundleId: "com.example.app", appName: "Example", browser: nil)

    private let alice = FakeVault.account("a1", email: "alice@example.com", unlocked: true)
    private var row = ItemRow(
        item: ItemRef(accountId: "a1", cipherId: "c1"), accountLabel: "alice@example.com",
        kind: .login, name: "Example", subtitle: "user-1", firstHost: "example.com",
        favorite: false, reprompt: false, hasTotp: true, contextMatch: false)
    private var item: ItemRef { row.item }

    private var vault: FakeVault!
    private var state: AppState!
    private var model: SearchModel!
    private var pasteboard: NSPasteboard!
    private var reprompt: FakeReprompt!
    private var driver: FakeFillDriver!
    private var accessibility: FakeAccessibility!
    private var reader: FakeContextReader!
    private var confirmer: FakeFillConfirm!
    private var frontmost: FakeFrontmost!
    private var controller: FillController!
    private var hideCalls = 0
    private var panelVisible = true
    private var messages: [String] = []
    private var sleeps: [Duration] = []
    /// The reveal calls before the fill (the panel's detail reads its plain fields).
    private var revealBaseline = 0

    /// The reveal calls of the fill.
    private var fillReveals: [FakeVault.RevealRequest] {
        Array(vault.revealRequests.dropFirst(revealBaseline))
    }

    private func setUpController(
        target: FillTarget = FillControllerTests.nativeApp, settings: Settings = Settings(),
        withUsername: Bool = true
    ) {
        vault = FakeVault(accounts: [alice])
        vault.rows = [row]
        var fields = [
            FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
            FieldView(field: .totp, label: "TOTP", sensitivity: .secret, copyable: true),
        ]
        var values: [FieldKey: String] = [.password: "pass-1"]
        if withUsername {
            fields.insert(
                FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                at: 0)
            values[.username] = "user-1"
        }
        vault.details[item] = ItemDetail(
            row: row, uris: [UriView(index: 0, uri: "https://example.com/login", host: "example.com")],
            fields: fields, viewPassword: true)
        vault.fieldValues[item] = values
        vault.totpCodes[item] = TotpCode(code: "123456", secondsLeft: 20)
        state = AppState(vault: vault, settings: settings)
        state.refreshAccounts()
        let clock = ManualClock()
        model = SearchModel(appState: state, clock: clock)
        model.panelDidShow(target: target)
        let pasteboardName = NSPasteboard.Name("qv-fill-test-\(UUID().uuidString)")
        pasteboard = NSPasteboard(name: pasteboardName)
        addTeardownBlock { @MainActor in NSPasteboard(name: pasteboardName).releaseGlobally() }
        reprompt = FakeReprompt { _ in false }
        let actions = ItemActions(
            appState: state, model: model,
            clipboard: Clipboard(pasteboard: pasteboard, clock: clock),
            reprompt: reprompt, largeType: SpyLargeType(),
            openURL: { _ in false }, closePanel: {}, restorePanel: {}, showCopied: {})
        driver = FakeFillDriver()
        accessibility = FakeAccessibility()
        reader = FakeContextReader(target: target, url: URL(string: "https://example.com/login"))
        confirmer = FakeFillConfirm()
        frontmost = FakeFrontmost(fallback: target.pid)
        hideCalls = 0
        panelVisible = true
        messages = []
        sleeps = []
        controller = FillController(
            appState: state, actions: actions, model: model,
            clipboard: Clipboard(pasteboard: pasteboard, clock: clock),
            driver: driver, accessibility: accessibility, contextReader: reader,
            confirmer: confirmer, frontmost: frontmost,
            hidePanel: { [unowned self] in
                hideCalls += 1
                panelVisible = false
            },
            isPanelVisible: { [unowned self] in panelVisible },
            showMessage: { [unowned self] in messages.append($0) },
            sleep: { [unowned self] in sleeps.append($0) })
        revealBaseline = vault.revealRequests.count
    }

    // MARK: Brief

    /// Safety check 1: the front app changed after the panel hid. Nothing is sent.
    func testFillStopsWhenFrontmostAppChanged() async {
        setUpController()
        frontmost.fallback = 999

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .stopped(.targetChanged))
        XCTAssertFalse(driver.sentAnything)
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 1)
        // The wait is bounded: 500 ms in steps of 10 ms.
        XCTAssertLessThanOrEqual(sleeps.count, 50)
        XCTAssertTrue(sleeps.allSatisfy { $0 == .milliseconds(10) })
        // The panel is hidden: the HUD shows the message.
        XCTAssertEqual(messages, [FillError.targetChanged.message])
        XCTAssertTrue(vault.recordedUses.isEmpty)
    }

    /// Safety check 2: the tab moved to another site. The URL is read again at fill time,
    /// and the prompt names the new host. A "Cancel" sends nothing.
    func testFillAsksWhenPageChanged() async {
        setUpController(target: Self.safari)
        reader.url = URL(string: "https://evil.example.net/login")
        vault.pageMatchResult = .noMatch

        let outcome = await controller.fill(item, mode: .login, target: Self.safari)

        XCTAssertEqual(outcome, .cancelled)
        XCTAssertEqual(reader.pageURLRequests, [Self.safari])
        XCTAssertEqual(vault.pageMatchRequests.map(\.pageURL), ["https://evil.example.net/login"])
        XCTAssertEqual(confirmer.hosts, ["evil.example.net"])
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 0)
        // No value was read for a fill that did not happen.
        XCTAssertTrue(fillReveals.isEmpty)
        XCTAssertTrue(messages.isEmpty)
    }

    func testFillAsksWhenURLUnreadable() async {
        setUpController(target: Self.safari)
        reader.url = nil
        confirmer.answer = true

        let outcome = await controller.fill(item, mode: .login, target: Self.safari)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(confirmer.hosts, [nil])
        XCTAssertTrue(vault.pageMatchRequests.isEmpty)
        XCTAssertEqual(driver.calls, [.focused, .type("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    func testMatchingPageFillsWithoutPrompt() async {
        setUpController(target: Self.safari)
        vault.pageMatchResult = .matches

        let outcome = await controller.fill(item, mode: .loginAndSubmit, target: Self.safari)

        XCTAssertEqual(outcome, .filled)
        XCTAssertTrue(confirmer.hosts.isEmpty)
        // A browser: every value is typed, then Return.
        XCTAssertEqual(
            driver.calls,
            [.focused, .type("user-1"), .press(.tab), .secureFocus, .type("pass-1"), .press(.returnKey)])
        XCTAssertEqual(driver.pids, [Self.safari.pid])
        XCTAssertEqual(hideCalls, 1)
    }

    /// `.noUris` and `.badUrl` also ask: only `.matches` fills without a prompt.
    func testEveryOtherPageResultAsks() async {
        for result: PageMatch in [.noMatch, .noUris, .badUrl] {
            setUpController(target: Self.safari)
            vault.pageMatchResult = result
            let outcome = await controller.fill(item, mode: .login, target: Self.safari)
            XCTAssertEqual(outcome, .cancelled, "\(result)")
            XCTAssertEqual(confirmer.hosts, ["example.com"], "\(result)")
            XCTAssertEqual(driver.calls, [], "\(result)")
        }
    }

    func testNativeAppSkipsPageCheck() async {
        setUpController(target: Self.nativeApp)
        driver.setValueResult = true

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertTrue(vault.pageMatchRequests.isEmpty)
        XCTAssertTrue(reader.pageURLRequests.isEmpty)
        XCTAssertTrue(confirmer.hosts.isEmpty)
        // A native app: the first value is set with Accessibility, the rest typed after Tab.
        XCTAssertEqual(driver.calls, [.focused, .setValue("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    /// No Accessibility permission: the system prompt shows once per run of the app, nothing
    /// is sent, the panel stays, and its notice has the "Open System Settings" button.
    func testFillWithoutPermissionShowsNotice() async {
        setUpController()
        accessibility.isTrusted = false

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .stopped(.notTrusted))
        XCTAssertEqual(accessibility.promptCalls, 1)
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 0)
        XCTAssertTrue(fillReveals.isEmpty)
        XCTAssertEqual(model.notice, FillError.notTrusted.message)
        XCTAssertTrue(messages.isEmpty)
        let action = try? XCTUnwrap(model.noticeAction)
        XCTAssertEqual(action?.title, String(localized: "Open System Settings"))
        action?.perform()
        XCTAssertEqual(accessibility.openSettingsCalls, 1)

        // A second try does not show the system prompt again.
        let again = await controller.fill(item, mode: .login, target: Self.nativeApp)
        XCTAssertEqual(again, .stopped(.notTrusted))
        XCTAssertEqual(accessibility.promptCalls, 1)
        XCTAssertEqual(driver.calls, [])
    }

    func testRepromptDeclinedFillsNothing() async {
        row.reprompt = true
        setUpController()
        vault.repromptItems = [item]
        reprompt.answer = { _ in false }

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .cancelled)
        XCTAssertEqual(reprompt.accountIds, ["a1"])
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 0)
        XCTAssertTrue(vault.recordedUses.isEmpty)
    }

    func testRepromptGrantedFills() async {
        row.reprompt = true
        setUpController()
        vault.repromptItems = [item]
        reprompt.answer = { [unowned self] accountId in
            vault.grant(accountId: accountId)
            return true
        }

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(reprompt.accountIds, ["a1"])
        XCTAssertEqual(
            driver.calls,
            [.focused, .setValue("user-1"), .type("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    func testValuesAreReadForFill() async {
        setUpController()

        _ = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertFalse(fillReveals.isEmpty)
        XCTAssertTrue(fillReveals.allSatisfy { $0.purpose == .fill })
        XCTAssertEqual(Set(fillReveals.map(\.field)), [.username, .password])
    }

    func testCopiesTOTPAfterFill() async {
        setUpController()

        _ = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(pasteboard.string(forType: .string), "123456")
        XCTAssertNotNil(pasteboard.data(forType: Clipboard.concealedType))

        var settings = Settings()
        settings.copyTOTPAfterFill = false
        setUpController(settings: settings)
        pasteboard.clearContents()

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertNil(pasteboard.string(forType: .string))
    }

    /// The code fill types the code and does not copy it as well.
    func testTotpFillTypesCodeOnly() async {
        setUpController()

        let outcome = await controller.fill(item, mode: .totp, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(driver.calls, [.focused, .setValue("123456"), .type("123456")])
        XCTAssertNil(pasteboard.string(forType: .string))
        XCTAssertTrue(fillReveals.isEmpty)
    }

    func testRecordsUseAfterFill() async {
        setUpController()

        _ = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(vault.recordedUses, [item])
    }

    // MARK: More

    /// The target comes to the front a little after the panel hid: the fill waits for it.
    func testFillWaitsForTargetToComeFront() async {
        setUpController()
        frontmost.sequence = [nil, 1, Self.nativeApp.pid]

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(sleeps.count, 2)
    }

    /// The panel still has the keyboard: the fill waits, then stops.
    func testFillStopsWhilePanelIsKey() async {
        setUpController()
        controller.isPanelKey = { true }

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .stopped(.targetChanged))
        XCTAssertEqual(driver.calls, [])
    }

    /// No username and the focus is not a password field: nothing is typed, the HUD says to
    /// click the password field.
    func testNoUsernameNeedsPasswordField() async {
        setUpController(withUsername: false)
        driver.focused = .text

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .stopped(.needsPasswordField))
        XCTAssertEqual(driver.calls, [.focused])
        XCTAssertEqual(messages, [FillError.needsPasswordField.message])
        XCTAssertTrue(vault.recordedUses.isEmpty)
        XCTAssertNil(pasteboard.string(forType: .string))
    }

    /// A password field gets the password only (no username, no Tab).
    func testSecureFocusTypesPasswordOnly() async {
        setUpController()
        driver.focused = .secure

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(driver.calls, [.focused, .setValue("pass-1"), .type("pass-1")])
    }

    /// Secure keyboard entry: `runFill` stops before the first key, and the HUD says why.
    func testSecureInputStopsWithMessage() async {
        setUpController()
        driver.secureInputOn = true

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .stopped(.secureInput))
        XCTAssertFalse(driver.sentAnything)
        XCTAssertEqual(messages, [FillError.secureInput.message])
        XCTAssertNil(pasteboard.string(forType: .string))
    }

    /// Only login items fill.
    func testNonLoginItemFillsNothing() async {
        row.kind = .card
        setUpController()

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .cancelled)
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 0)
    }

    // MARK: Final review fixes (R9-R12)

    /// R9: the page changes while the site prompt is open. The URL is read again after the
    /// user confirms. The new host is not the confirmed host and does not match: nothing is
    /// sent.
    func testPageChangedDuringPromptStops() async {
        setUpController(target: Self.safari)
        reader.urls = [URL(string: "https://a.example/login"), URL(string: "https://b.example.net/login")]
        vault.pageMatchResult = .noMatch
        confirmer.answer = true

        let outcome = await controller.fill(item, mode: .login, target: Self.safari)

        XCTAssertEqual(outcome, .stopped(.targetChanged))
        XCTAssertEqual(confirmer.hosts, ["a.example"])
        XCTAssertEqual(reader.pageURLRequests.count, 2)
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 0)
        XCTAssertTrue(fillReveals.isEmpty)
        XCTAssertEqual(model.notice, FillError.targetChanged.message)
    }

    /// R9: the page read after the prompt has the confirmed host: the fill goes on.
    func testConfirmedHostStillShownFills() async {
        setUpController(target: Self.safari)
        reader.urls = [URL(string: "https://a.example/login"), URL(string: "https://a.example/other")]
        vault.pageMatchResult = .noMatch
        confirmer.answer = true

        let outcome = await controller.fill(item, mode: .login, target: Self.safari)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(reader.pageURLRequests.count, 2)
        XCTAssertEqual(driver.calls, [.focused, .type("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    /// R9: the URL could not be read for the prompt, and then the page became a matching
    /// page: the fill goes on.
    func testUnknownSiteThenMatchingPageFills() async {
        setUpController(target: Self.safari)
        reader.urls = [nil, URL(string: "https://example.com/login")]
        vault.pageMatchResult = .matches
        confirmer.answer = true

        let outcome = await controller.fill(item, mode: .login, target: Self.safari)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(confirmer.hosts, [nil])
    }

    /// R9: the prompt said "unknown site", and then a page that does not match loaded.
    func testUnknownSiteThenOtherPageStops() async {
        setUpController(target: Self.safari)
        reader.urls = [nil, URL(string: "https://b.example.net/login")]
        vault.pageMatchResult = .noMatch
        confirmer.answer = true

        let outcome = await controller.fill(item, mode: .login, target: Self.safari)

        XCTAssertEqual(outcome, .stopped(.targetChanged))
        XCTAssertEqual(driver.calls, [])
    }

    /// R10: a browser that is not in the list (`.other`) always asks ("unknown site"), and
    /// after a yes it types every value (no Accessibility write).
    func testOtherBrowserAlwaysAsks() async {
        let other = FillTarget(
            pid: 5151, bundleId: "com.example.browser", appName: "Browser", browser: .other)
        setUpController(target: other)
        reader.url = nil
        vault.pageMatchResult = .matches

        let declined = await controller.fill(item, mode: .login, target: other)

        XCTAssertEqual(declined, .cancelled)
        XCTAssertEqual(confirmer.hosts, [nil])
        XCTAssertEqual(driver.calls, [])

        confirmer.answer = true
        let outcome = await controller.fill(item, mode: .login, target: other)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(confirmer.hosts, [nil, nil])
        XCTAssertEqual(driver.calls, [.focused, .type("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    /// R11: the keys of the shortcut are still down after the panel hid. The fill waits
    /// until they are released, then types.
    func testWaitsForModifierRelease() async {
        setUpController()
        driver.modifiersHeldReads = 3

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(driver.modifierReads, 4)
        XCTAssertEqual(sleeps.count, 3)
        XCTAssertTrue(sleeps.allSatisfy { $0 == .milliseconds(10) })
        XCTAssertEqual(driver.calls, [.focused, .setValue("user-1"), .type("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    /// R11: the keys are never released: after 1 s the fill stops, and nothing is sent.
    func testModifierHeldStops() async {
        setUpController()
        driver.modifiersAlwaysHeld = true

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .stopped(.modifierHeld))
        XCTAssertFalse(driver.sentAnything)
        XCTAssertEqual(driver.calls, [])
        // The wait is bounded: 1 s in steps of 10 ms.
        XCTAssertEqual(sleeps.count, 100)
        XCTAssertTrue(sleeps.allSatisfy { $0 == .milliseconds(10) })
        XCTAssertEqual(messages, [FillError.modifierHeld.message])
        XCTAssertTrue(vault.recordedUses.isEmpty)
    }

    /// R12: in any browser a focus that is not known stops the fill: the password could
    /// otherwise go into the wrong field.
    func testBrowserUnknownFocusStops() async {
        for kind: Browser in [.safari, .chromium, .firefox, .other] {
            let target = FillTarget(pid: 6262, bundleId: "com.example.b", appName: "B", browser: kind)
            setUpController(target: target)
            vault.pageMatchResult = .matches
            confirmer.answer = true
            driver.focused = .unknown

            let outcome = await controller.fill(item, mode: .login, target: target)

            XCTAssertEqual(outcome, .stopped(.focusUnknown), "\(kind)")
            XCTAssertEqual(driver.calls, [.focused], "\(kind)")
            XCTAssertEqual(driver.focusBrowsers, [kind], "\(kind)")
            XCTAssertEqual(messages, [FillError.focusUnknown.message], "\(kind)")
            XCTAssertTrue(vault.recordedUses.isEmpty, "\(kind)")
        }
    }

    /// R12: a native app keeps the old rule: an unknown focus gets username, Tab, password.
    func testNativeUnknownFocusStillFills() async {
        setUpController()
        driver.focused = .unknown

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .filled)
        XCTAssertEqual(driver.focusBrowsers, [nil])
        XCTAssertEqual(
            driver.calls, [.focused, .setValue("user-1"), .type("user-1"), .press(.tab), .secureFocus, .type("pass-1")])
    }

    /// A value that cannot be read shows its message in the panel and fills nothing.
    func testRevealErrorFillsNothing() async {
        setUpController()
        vault.fieldValues[item] = [.username: "user-1"]

        let outcome = await controller.fill(item, mode: .login, target: Self.nativeApp)

        XCTAssertEqual(outcome, .cancelled)
        XCTAssertEqual(driver.calls, [])
        XCTAssertEqual(hideCalls, 0)
        XCTAssertEqual(model.notice, UserFacingError.unknownItem.message)
    }
}
