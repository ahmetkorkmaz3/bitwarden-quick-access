import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

/// A reprompt that answers from a closure and counts its calls.
@MainActor
final class FakeReprompt: RepromptPresenting {
    var answer: (String) -> Bool
    /// Set: `confirm` gives it instead of the answer's granted or declined.
    var outcome: RepromptOutcome?
    private(set) var accountIds: [String] = []
    private(set) var cancelCalls = 0
    var isOpen: Bool { false }

    init(answer: @escaping (String) -> Bool) { self.answer = answer }

    func confirm(accountId: String) async -> RepromptOutcome {
        accountIds.append(accountId)
        let granted = answer(accountId)
        return outcome ?? (granted ? .granted : .declined)
    }

    func cancel() { cancelCalls += 1 }
}

@MainActor
final class SpyLargeType: LargeTypePresenting {
    private(set) var shown: [String] = []
    private(set) var closeCalls = 0
    private(set) var isOpen = false
    func show(_ value: String) {
        shown.append(value)
        isOpen = true
    }
    func close() {
        closeCalls += 1
        isOpen = false
    }
}

@MainActor
final class FakeBiometric: BiometricVerifier {
    var result: Bool
    private(set) var accounts: [String] = []
    init(result: Bool) { self.result = result }
    func verify(account: String) async -> Bool {
        accounts.append(account)
        return result
    }
}

/// The item actions with a fake vault, a named pasteboard and a manual clock. No test opens
/// a URL, a window or the general pasteboard.
@MainActor
final class ItemActionsTests: XCTestCase {
    private let alice = FakeVault.account("a1", email: "alice@example.com", unlocked: true)
    private let row = ItemRow(
        item: ItemRef(accountId: "a1", cipherId: "c1"), accountLabel: "alice@example.com",
        kind: .login, name: "Item 1", subtitle: "user-1", firstHost: "example.com",
        favorite: false, reprompt: false, hasTotp: true, contextMatch: false)
    private var item: ItemRef { row.item }

    private var vault: FakeVault!
    private var state: AppState!
    private var model: SearchModel!
    private var clock: ManualClock!
    private var pasteboard: NSPasteboard!
    private var reprompt: FakeReprompt!
    private var largeType: SpyLargeType!
    private var actions: ItemActions!
    private var openedURLs: [URL] = []
    private var closePanelCalls = 0
    private var restorePanelCalls = 0
    private var copiedNotes = 0

    private func setUpActions(
        uris: [String] = ["example.com/login"], settings: Settings = Settings(),
        values: [FieldKey: String]? = nil
    ) {
        vault = FakeVault(accounts: [alice])
        vault.rows = [row]
        vault.details[item] = ItemDetail(
            row: row,
            uris: uris.enumerated().map { UriView(index: UInt32($0.offset), uri: $0.element, host: nil) },
            fields: [
                FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
            ],
            viewPassword: true)
        var fieldValues = values ?? [.username: "user-1", .password: "abcdefghij"]
        for (index, uri) in uris.enumerated() { fieldValues[.uri(index: UInt32(index))] = uri }
        vault.fieldValues[item] = fieldValues
        vault.totpCodes[item] = TotpCode(code: "123456", secondsLeft: 20)
        state = AppState(vault: vault, settings: settings)
        state.refreshAccounts()
        clock = ManualClock()
        model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        model.refresh()
        let pasteboardName = NSPasteboard.Name("qv-test-\(UUID().uuidString)")
        pasteboard = NSPasteboard(name: pasteboardName)
        addTeardownBlock { @MainActor in NSPasteboard(name: pasteboardName).releaseGlobally() }
        reprompt = FakeReprompt { _ in false }
        largeType = SpyLargeType()
        openedURLs = []
        closePanelCalls = 0
        restorePanelCalls = 0
        copiedNotes = 0
        actions = ItemActions(
            appState: state, model: model,
            clipboard: Clipboard(pasteboard: pasteboard, clock: clock),
            reprompt: reprompt, largeType: largeType,
            openURL: { [unowned self] url in openedURLs.append(url); return true },
            closePanel: { [unowned self] in closePanelCalls += 1 },
            restorePanel: { [unowned self] in restorePanelCalls += 1 },
            showCopied: { [unowned self] in copiedNotes += 1 })
    }

    private var copyRequests: [FakeVault.RevealRequest] {
        vault.revealRequests.filter { $0.purpose == .copy }
    }

    // MARK: Brief

    func testRepromptThenRetrySucceeds() async {
        setUpActions()
        vault.repromptItems = [item]
        reprompt.answer = { [unowned self] accountId in
            vault.grant(accountId: accountId)
            return true
        }

        await actions.copy(field: .password)

        XCTAssertEqual(reprompt.accountIds, ["a1"])
        // The first call asked for the reprompt; the second (after it) succeeded.
        XCTAssertEqual(copyRequests.count, 2)
        XCTAssertEqual(pasteboard.string(forType: .string), "abcdefghij")
        XCTAssertEqual(vault.recordedUses, [item])
        XCTAssertEqual(closePanelCalls, 1)
        XCTAssertEqual(copiedNotes, 1)
    }

    func testRepromptCancelDoesNothing() async {
        setUpActions()
        vault.repromptItems = [item]
        reprompt.answer = { _ in false }

        await actions.copy(field: .password)
        await actions.toggleReveal(field: .password)
        await actions.showLargeType(field: .password)

        XCTAssertEqual(reprompt.accountIds.count, 3)
        XCTAssertNil(pasteboard.string(forType: .string))
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertTrue(largeType.shown.isEmpty)
        XCTAssertTrue(vault.recordedUses.isEmpty)
        XCTAssertEqual(closePanelCalls, 0)
        XCTAssertEqual(copiedNotes, 0)
        XCTAssertNil(model.notice)
        // No retry after a cancel.
        XCTAssertEqual(copyRequests.count, 1)
    }

    func testHiddenPasswordShowsMessage() async {
        setUpActions()
        vault.hiddenFields[item] = [.password]

        await actions.copy(field: .password)
        XCTAssertEqual(model.notice, String(localized: "Hidden by your organization"))
        await actions.toggleReveal(field: .password)
        await actions.showLargeType(field: .password)

        XCTAssertNil(pasteboard.string(forType: .string))
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertTrue(largeType.shown.isEmpty)
        XCTAssertTrue(vault.recordedUses.isEmpty)
        XCTAssertEqual(closePanelCalls, 0)
        XCTAssertEqual(reprompt.accountIds, [])
        XCTAssertEqual(model.notice, String(localized: "Hidden by your organization"))
    }

    func testCopyRecordsUse() async {
        var settings = Settings()
        settings.clipboardSeconds = 30
        setUpActions(settings: settings)

        await actions.copy(field: .username)

        XCTAssertEqual(copyRequests, [FakeVault.RevealRequest(item: item, field: .username, purpose: .copy)])
        XCTAssertEqual(pasteboard.string(forType: .string), "user-1")
        XCTAssertTrue(pasteboard.types?.contains(Clipboard.concealedType) == true)
        XCTAssertEqual(vault.recordedUses, [item])
        XCTAssertEqual(closePanelCalls, 1)
        XCTAssertEqual(copiedNotes, 1)

        // The clear follows `Settings.clipboardSeconds`.
        clock.advance(by: .seconds(29))
        XCTAssertEqual(pasteboard.string(forType: .string), "user-1")
        clock.advance(by: .seconds(1))
        XCTAssertNil(pasteboard.string(forType: .string))
    }

    func testOpenURLRejectsJavascriptScheme() async {
        setUpActions(uris: ["javascript:alert(1)"])

        await actions.openURL(index: 0)

        XCTAssertTrue(openedURLs.isEmpty)
        XCTAssertTrue(vault.recordedUses.isEmpty)
        XCTAssertEqual(
            model.notice, String(localized: "Only web addresses (http and https) can be opened."))
        for refused in [
            "file:///etc/hosts", "myapp://open", "data:text/html,x", "JavaScript:alert(1)",
            "ftp://example.com", "vbscript:x", "",
        ] {
            XCTAssertNil(ItemActions.webURL(from: refused), refused)
        }
    }

    func testOpenURLAddsHttps() async {
        setUpActions(uris: ["example.com/login"])

        await actions.openURL(index: 0)

        XCTAssertEqual(openedURLs, [URL(string: "https://example.com/login")!])
        XCTAssertEqual(vault.recordedUses, [item])
        XCTAssertEqual(
            vault.revealRequests.last,
            FakeVault.RevealRequest(item: item, field: .uri(index: 0), purpose: .display))
        XCTAssertEqual(ItemActions.webURL(from: "http://example.com"), URL(string: "http://example.com"))
        XCTAssertEqual(ItemActions.webURL(from: "HTTPS://example.com/a"), URL(string: "HTTPS://example.com/a"))
        XCTAssertEqual(ItemActions.webURL(from: "localhost:8080"), URL(string: "https://localhost:8080"))
        XCTAssertEqual(ItemActions.webURL(from: "  example.com  "), URL(string: "https://example.com"))
    }

    func testLargeTypeGroupsByFour() async {
        XCTAssertEqual(LargeTypeWindow.grouped("abcdefghij"), "abcd efgh ij")
        XCTAssertEqual(LargeTypeWindow.grouped("abcd"), "abcd")
        XCTAssertEqual(LargeTypeWindow.grouped(""), "")

        // Digits and letters have different colors.
        let text = LargeTypeWindow.attributedText(for: "a1", fontSize: 40)
        XCTAssertEqual(text.string, "a1")
        let letter = text.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        let digit = text.attribute(.foregroundColor, at: 1, effectiveRange: nil) as? NSColor
        XCTAssertNotNil(letter)
        XCTAssertNotEqual(letter, digit)

        // The window gets the value as it is: the groups are for display only.
        setUpActions()
        await actions.showLargeType(field: .password)
        XCTAssertEqual(largeType.shown, ["abcdefghij"])
        XCTAssertEqual(
            vault.revealRequests.last,
            FakeVault.RevealRequest(item: item, field: .password, purpose: .display))
    }

    // MARK: More

    func testToggleRevealShowsThenHides() async {
        setUpActions()

        await actions.toggleReveal(field: .password)
        XCTAssertEqual(model.revealed, [.password: "abcdefghij"])
        XCTAssertEqual(vault.revealRequests.last?.purpose, .display)

        await actions.toggleReveal(field: .password)
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertTrue(vault.recordedUses.isEmpty)
    }

    func testCopyTOTPCopiesCode() async {
        setUpActions()

        await actions.copyTOTP()

        XCTAssertEqual(pasteboard.string(forType: .string), "123456")
        XCTAssertEqual(vault.recordedUses, [item])
        XCTAssertEqual(closePanelCalls, 1)
    }

    func testHooksRouteToActions() async {
        setUpActions()
        actions.connectHooks()

        model.handle(.copyUsername)
        let copied = await waitUntil { self.pasteboard.string(forType: .string) == "user-1" }
        XCTAssertTrue(copied)
        model.handle(.largeType)
        let shown = await waitUntil { self.largeType.shown == ["abcdefghij"] }
        XCTAssertTrue(shown)
    }

    func testPanelHideAndLockCloseWindows() {
        setUpActions()
        actions.panelDidHide()
        XCTAssertEqual(largeType.closeCalls, 1)
        XCTAssertEqual(reprompt.cancelCalls, 1)

        state.lockAll()
        XCTAssertEqual(largeType.closeCalls, 2)
        XCTAssertEqual(reprompt.cancelCalls, 2)
    }

    func testHooksUseTheItemOfTheKeyPress() async {
        setUpActions()
        let other = ItemRow(
            item: ItemRef(accountId: "a1", cipherId: "c2"), accountLabel: "alice@example.com",
            kind: .login, name: "Item 2", subtitle: "user-2", firstHost: nil,
            favorite: false, reprompt: false, hasTotp: false, contextMatch: false)
        vault.rows = [row, other]
        vault.details[other.item] = vault.details[item].map {
            ItemDetail(row: other, uris: [], fields: $0.fields, viewPassword: true)
        }
        vault.fieldValues[other.item] = [.username: "user-2", .password: "other-pass"]
        model.refresh()
        actions.connectHooks()

        // The selection moves before the action's task runs: the first item is copied.
        model.handle(.copyUsername)
        model.select(1)
        let copied = await waitUntil { self.pasteboard.string(forType: .string) != nil }
        XCTAssertTrue(copied)
        XCTAssertEqual(pasteboard.string(forType: .string), "user-1")
        XCTAssertEqual(vault.recordedUses, [item])
    }

    func testLargeTypeSkipsWhenSelectionChangedDuringReprompt() async {
        setUpActions()
        let other = ItemRow(
            item: ItemRef(accountId: "a1", cipherId: "c2"), accountLabel: "alice@example.com",
            kind: .login, name: "Item 2", subtitle: nil, firstHost: nil,
            favorite: false, reprompt: false, hasTotp: false, contextMatch: false)
        vault.rows = [row, other]
        vault.details[other.item] = ItemDetail(row: other, uris: [], fields: [], viewPassword: true)
        model.refresh()
        vault.repromptItems = [item]
        reprompt.answer = { [unowned self] accountId in
            vault.grant(accountId: accountId)
            model.select(1)
            return true
        }

        await actions.showLargeType(field: .password)
        XCTAssertTrue(largeType.shown.isEmpty)
    }

    /// A lock while the large type shows: the windows close and the panel hides. Another
    /// change of the accounts (an unlock): the panel takes the keyboard back. Nothing
    /// happens to the panel when no window was open.
    func testAccountsChangeClosesWindowsAndHidesOrRestoresPanel() async {
        setUpActions()
        await actions.showLargeType(field: .password)
        XCTAssertTrue(largeType.isOpen)
        vault.accountList.append(FakeVault.account("a2", email: "bob@example.com", unlocked: true))
        state.refreshAccounts()
        XCTAssertFalse(largeType.isOpen)
        XCTAssertEqual([restorePanelCalls, closePanelCalls], [1, 0])

        await actions.showLargeType(field: .password)
        state.lockAll()
        XCTAssertFalse(largeType.isOpen)
        XCTAssertEqual([restorePanelCalls, closePanelCalls], [1, 1])

        // No window open: no panel change.
        vault.accountList.removeLast()
        state.refreshAccounts()
        XCTAssertEqual([restorePanelCalls, closePanelCalls], [1, 1])
    }

    // MARK: Reprompt prompt (R5)

    func testRepromptTriesTouchIDFirst() async {
        var settings = Settings()
        settings.touchIDEnabled = true
        let biometric = FakeBiometric(result: true)
        var asked: [String] = []
        let prompt = RepromptPrompt(
            settings: { settings }, biometric: biometric,
            askPassword: { asked.append($0); return true })

        let granted = await prompt.confirm(accountId: "a1")
        XCTAssertEqual(granted, .granted)
        XCTAssertEqual(biometric.accounts, ["a1"])
        XCTAssertTrue(asked.isEmpty)

        // Touch ID fails: the master password is asked.
        biometric.result = false
        let second = await prompt.confirm(accountId: "a1")
        XCTAssertEqual(second, .granted)
        XCTAssertEqual(asked, ["a1"])
    }

    func testRepromptWithoutTouchIDAsksPassword() async {
        let biometric = FakeBiometric(result: true)
        var asked = 0
        let prompt = RepromptPrompt(
            settings: { Settings() }, biometric: biometric,
            askPassword: { _ in asked += 1; return false })

        let granted = await prompt.confirm(accountId: "a1")
        XCTAssertEqual(granted, .declined)
        XCTAssertTrue(biometric.accounts.isEmpty)
        XCTAssertEqual(asked, 1)
    }

    func testCancelStopsTouchIDCheck() async {
        var settings = Settings()
        settings.touchIDEnabled = true
        let biometric = WaitingBiometric()
        var asked = 0
        let prompt = RepromptPrompt(
            settings: { settings }, biometric: biometric,
            askPassword: { _ in asked += 1; return true })

        let confirm = Task { await prompt.confirm(accountId: "a1") }
        let started = await waitUntil { biometric.started }
        XCTAssertTrue(started)
        XCTAssertTrue(prompt.isOpen)

        prompt.cancel()
        let granted = await confirm.value
        XCTAssertEqual(granted, .interrupted)
        XCTAssertTrue(biometric.sawCancel)
        XCTAssertEqual(asked, 0)
        XCTAssertFalse(prompt.isOpen)
    }

    /// I-1: a reprompt that the app stopped (not the user) does not end in silence while the
    /// panel shows. A cancel by the user shows nothing.
    func testInterruptedRepromptShowsMessage() async {
        setUpActions()
        model.panelDidShow(target: nil)
        vault.repromptItems = [item]

        reprompt.outcome = .declined
        await actions.copy(field: .password)
        XCTAssertNil(model.notice, "The user cancelled: no message")

        reprompt.outcome = .interrupted
        await actions.copy(field: .password)
        XCTAssertEqual(model.notice, ItemActions.repromptInterruptedMessage)
        XCTAssertEqual(copiedNotes, 0, "Nothing was copied")
    }

    func testDefaultBiometricVerifierRefuses() async {
        let verified = await NoBiometricVerifier().verify(account: "a1")
        XCTAssertFalse(verified)
    }

    private func waitUntil(_ timeout: TimeInterval = 1, _ condition: () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while !condition() {
            if Date() > end { return false }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return true
    }
}

/// A Touch ID check that waits until its task is cancelled.
@MainActor
final class WaitingBiometric: BiometricVerifier {
    private(set) var started = false
    private(set) var sawCancel = false

    func verify(account: String) async -> Bool {
        started = true
        while !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(5))
        }
        sawCancel = true
        return false
    }
}
