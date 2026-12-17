import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

final class PanelControllerTests: XCTestCase {
    @MainActor
    private func makeController() -> (FakeVault, PanelController) {
        let vault = FakeVault()
        let state = AppState(vault: vault, settings: Settings())
        return (vault, PanelController(appState: state, contextReader: FakeContextReader()))
    }

    @MainActor
    func testToggleShowsThenHides() {
        let (_, controller) = makeController()
        XCTAssertFalse(controller.isVisible)

        controller.toggle()
        XCTAssertTrue(controller.isVisible)
        XCTAssertTrue(controller.panel.isVisible)

        controller.toggle()
        XCTAssertFalse(controller.isVisible)
        XCTAssertFalse(controller.panel.isVisible)
    }

    @MainActor
    func testResignKeyHides() {
        let (_, controller) = makeController()
        controller.show()
        XCTAssertTrue(controller.isVisible)

        // No window of this app takes the keyboard (a click in another app): the panel hides
        // on the next turn. `resignKey()` called by hand leaves the panel key in AppKit, so
        // the key window is set here.
        controller.keyWindowProvider = { nil }
        controller.panel.resignKey()
        XCTAssertTrue(waitUntil { !controller.isVisible })
    }

    @MainActor
    func testEscapeHides() throws {
        let (_, controller) = makeController()
        controller.show()
        let escape = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: controller.panel.windowNumber, context: nil,
            characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        controller.panel.sendEvent(escape)
        XCTAssertFalse(controller.isVisible)
    }

    @MainActor
    func testShowTouchesVault() {
        let (vault, controller) = makeController()
        controller.show()
        XCTAssertEqual(vault.touchCalls, 1)
        controller.hide()
        XCTAssertEqual(vault.touchCalls, 1)
        controller.toggle()
        XCTAssertEqual(vault.touchCalls, 2)
        controller.hide()
    }

    @MainActor
    func testPanelIsCreatedOnce() {
        let before = SearchPanel.createdCount
        let (_, controller) = makeController()
        let panel = controller.panel
        for _ in 0..<3 {
            controller.show()
            controller.hide()
            controller.toggle()
            controller.toggle()
        }
        XCTAssertTrue(controller.panel === panel)
        XCTAssertEqual(SearchPanel.createdCount - before, 1)
    }

    @MainActor
    func testPanelStyleAndPlacement() throws {
        let (_, controller) = makeController()
        let panel = controller.panel
        XCTAssertTrue(panel.styleMask.contains(.nonactivatingPanel))
        XCTAssertTrue(panel.styleMask.contains(.fullSizeContentView))
        XCTAssertFalse(panel.styleMask.contains(.titled))
        XCTAssertEqual(panel.level, .floating)
        XCTAssertEqual(panel.collectionBehavior, [.canJoinAllSpaces, .fullScreenAuxiliary])
        XCTAssertTrue(panel.canBecomeKey)
        XCTAssertFalse(panel.hidesOnDeactivate)

        controller.show()
        defer { controller.hide() }
        let screen = try XCTUnwrap(NSScreen.main ?? NSScreen.screens.first)
        let frame = panel.frame
        // Plan 6: 640 pt wide, as high as its content (no account: the empty state).
        XCTAssertEqual(frame.size, NSSize(width: 640, height: controller.content.preferredHeight))
        XCTAssertEqual(frame.midX, screen.frame.midX, accuracy: 1)
        XCTAssertEqual(screen.frame.maxY - frame.maxY, screen.frame.height * 0.2, accuracy: 1)
    }

    // MARK: Plan 6: height, Esc and the new shortcuts

    @MainActor
    func testFrameKeepsTopEdgeForAnyHeight() throws {
        let screen = try XCTUnwrap(NSScreen.main ?? NSScreen.screens.first)
        let short = SearchPanel.frame(on: screen, contentHeight: 56)
        let tall = SearchPanel.frame(on: screen, contentHeight: 420)
        XCTAssertEqual(short.maxY, tall.maxY)
        XCTAssertEqual(short.width, 640)
        XCTAssertEqual(tall.height, 420)
        XCTAssertEqual(short.midX, screen.frame.midX, accuracy: 1)
    }

    @MainActor
    func testContentHeightChangeResizesPanelKeepingTop() {
        let (_, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        let top = controller.panel.frame.maxY
        controller.contentHeightDidChange(300)
        XCTAssertEqual(controller.panel.frame.height, 300)
        XCTAssertEqual(controller.panel.frame.maxY, top)
    }

    @MainActor
    func testTypingResizesPanel() {
        let (vault, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        vault.rows = []
        controller.content.query = "nothing"
        XCTAssertTrue(waitUntil { controller.panel.frame.height == controller.content.preferredHeight })
    }

    @MainActor
    func testEscapeClosesDetailBeforePanel() throws {
        let (_, controller) = makeReadyController()
        controller.show()
        controller.content.openDetail()
        let escape = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: controller.panel.windowNumber, context: nil,
            characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        controller.panel.sendEvent(escape)
        XCTAssertTrue(controller.isVisible)
        XCTAssertFalse(controller.content.isDetailOpen)
        controller.panel.sendEvent(escape)
        XCTAssertFalse(controller.isVisible)
    }

    @MainActor
    func testCommandKAndSlashReachModel() {
        let (_, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        XCTAssertTrue(controller.panel.onShortcut(.actions))
        XCTAssertEqual(controller.content.overlay, .actions)
        XCTAssertTrue(controller.panel.onShortcut(.shortcuts))
        XCTAssertEqual(controller.content.overlay, .shortcuts)
    }

    /// Spins the run loop until `condition` holds or `timeout` passes.
    @MainActor
    private func waitUntil(_ timeout: TimeInterval = 1, _ condition: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while !condition(), Date() < end {
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }
        return condition()
    }

    @MainActor
    func testShowFocusesSearchField() throws {
        let (_, controller) = makeController()
        controller.show()
        defer { controller.hide() }
        let panel = controller.panel

        XCTAssertTrue(waitUntil { panel.isKeyWindow })
        XCTAssertTrue(waitUntil {
            (panel.firstResponder as? NSTextView)?.delegate is NSTextField
        }, "first responder is \(String(describing: panel.firstResponder))")

        let editor = try XCTUnwrap(panel.firstResponder as? NSTextView)
        editor.insertText("github", replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertTrue(waitUntil { controller.content.query == "github" },
                      "query is \(controller.content.query)")
    }

    @MainActor
    func testFocusReturnsOnEveryShow() {
        // Plan 6: the search field takes text only while the panel searches (an open
        // account). Without an account the "Sign In" button takes Enter.
        let (_, controller) = makeReadyController()
        let panel = controller.panel
        for _ in 0..<2 {
            controller.show()
            XCTAssertTrue(waitUntil { (panel.firstResponder as? NSTextView)?.delegate is NSTextField })
            panel.makeFirstResponder(nil)
            controller.hide()
        }
    }

    @MainActor
    func testResignKeyToOwnWindowKeepsPanel() {
        let (_, controller) = makeController()
        controller.show()
        defer { controller.hide() }
        XCTAssertTrue(waitUntil { controller.panel.isKeyWindow })

        // A window of this app (a reprompt or large type window of a later task) takes the
        // keyboard: the panel stays.
        let own = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
            styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: false)
        own.isReleasedWhenClosed = false
        own.makeKeyAndOrderFront(nil)
        defer { own.orderOut(nil) }
        XCTAssertTrue(waitUntil { own.isKeyWindow })
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        XCTAssertTrue(controller.isVisible)
    }

    /// R11: an own window (reprompt, large type) lost the keyboard to another app. The
    /// panel is not key and no own window is key: the panel hides.
    @MainActor
    func testOwnWindowLostKeyHidesPanel() {
        let (_, controller) = makeController()
        controller.show()
        controller.keyWindowProvider = { nil }

        controller.auxiliaryWindowDidClose(lostKey: true)
        XCTAssertTrue(waitUntil { !controller.isVisible })
    }

    /// R11: the own window lost the keyboard to the panel (a click in the panel): it stays.
    @MainActor
    func testOwnWindowLostKeyToPanelKeepsPanel() {
        let (_, controller) = makeController()
        controller.show()
        defer { controller.hide() }
        let panel = controller.panel
        controller.keyWindowProvider = { panel }

        controller.auxiliaryWindowDidClose(lostKey: true)
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        XCTAssertTrue(controller.isVisible)
    }

    /// R11: the user closed the own window (Esc, a click, Cancel, OK): the panel takes the
    /// keyboard back, so it does not stay on screen without it.
    @MainActor
    func testOwnWindowDismissedGivesKeyBackToPanel() {
        let (_, controller) = makeController()
        controller.show()
        defer { controller.hide() }
        let own = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
            styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: false)
        own.isReleasedWhenClosed = false
        own.makeKeyAndOrderFront(nil)
        XCTAssertTrue(waitUntil { own.isKeyWindow })
        own.orderOut(nil)

        controller.auxiliaryWindowDidClose(lostKey: false)
        XCTAssertTrue(waitUntil { controller.panel.isKeyWindow })
        XCTAssertTrue(controller.isVisible)
    }

    @MainActor
    func testHideRunsOnHide() {
        let (_, controller) = makeController()
        var calls = 0
        controller.onHide = { calls += 1 }
        controller.show()
        controller.hide()
        controller.hide()
        XCTAssertEqual(calls, 1)
    }

    @MainActor
    private func makeReadyController() -> (FakeVault, PanelController) {
        let (vault, state) = makeReadyState()
        let controller = PanelController(appState: state, contextReader: FakeContextReader())
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        controller.content.query = "item"
        return (vault, controller)
    }

    @MainActor
    private func makeReadyState() -> (FakeVault, AppState) {
        let vault = FakeVault(accounts: [FakeVault.account("a1", email: "a@example.com", unlocked: true)])
        vault.rows = ["1", "2"].map {
            ItemRow(
                item: ItemRef(accountId: "a1", cipherId: $0), accountLabel: "a@example.com",
                kind: .login, name: "Item \($0)", subtitle: nil, firstHost: nil,
                favorite: false, reprompt: false, hasTotp: false, contextMatch: false)
        }
        for row in vault.rows {
            vault.details[row.item] = ItemDetail(
                row: row, uris: [],
                fields: [
                    FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                    FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
                ],
                viewPassword: true)
        }
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        return (vault, state)
    }

    // MARK: Own windows and account changes (R11)

    /// The panel, wired like the app, with own windows that really take the keyboard.
    @MainActor
    private func makeWiredPanel(
        largeType: WindowLargeType = WindowLargeType(), reprompt: any RepromptPresenting = WindowReprompt()
    ) -> (FakeVault, AppState, PanelController, ItemActions) {
        let (vault, state) = makeReadyState()
        let item = ItemRef(accountId: "a1", cipherId: "1")
        vault.fieldValues[item] = [.username: "user-1", .password: "test-pass"]
        let controller = PanelController(appState: state, contextReader: FakeContextReader())
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        controller.content.query = "item"
        let name = NSPasteboard.Name("qv-test-\(UUID().uuidString)")
        addTeardownBlock { @MainActor in NSPasteboard(name: name).releaseGlobally() }
        let actions = ItemActions(
            appState: state, model: controller.content,
            clipboard: Clipboard(pasteboard: NSPasteboard(name: name), clock: ManualClock()),
            reprompt: reprompt, largeType: largeType,
            openURL: { _ in false },
            closePanel: { [weak controller] in controller?.hide() },
            restorePanel: { [weak controller] in controller?.auxiliaryWindowDidClose(lostKey: false) },
            showCopied: {})
        controller.onHide = { [weak actions] in actions?.panelDidHide() }
        return (vault, state, controller, actions)
    }

    /// Never on screen without the keyboard.
    @MainActor
    private func isDefined(_ controller: PanelController) -> Bool {
        !controller.isVisible || controller.panel.isKeyWindow
    }

    /// Waits without holding the main actor, so the actions' tasks can run.
    @MainActor
    private func eventually(
        _ timeout: TimeInterval = 1, file: StaticString = #filePath, line: UInt = #line,
        _ condition: () -> Bool
    ) async {
        let end = Date().addingTimeInterval(timeout)
        while !condition(), Date() < end {
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(condition(), file: file, line: line)
    }

    @MainActor
    func testAccountsChangeWhileLargeTypeOpenRestoresOrHidesPanel() async {
        let largeType = WindowLargeType()
        let (vault, state, controller, actions) = makeWiredPanel(largeType: largeType)
        defer { controller.hide() }
        controller.show()
        await eventually { controller.panel.isKeyWindow }

        // A change without a lock (another account is added): the panel gets the keyboard.
        await actions.showLargeType(field: .password)
        await eventually { largeType.window?.isKeyWindow == true }
        XCTAssertTrue(controller.isVisible)
        vault.accountList.append(FakeVault.account("a2", email: "b@example.com", unlocked: true))
        state.refreshAccounts()
        XCTAssertFalse(largeType.isOpen)
        await eventually { controller.panel.isKeyWindow }
        XCTAssertTrue(controller.isVisible)
        XCTAssertTrue(isDefined(controller))

        // A lock: the panel hides.
        await actions.showLargeType(field: .password)
        await eventually { largeType.window?.isKeyWindow == true }
        state.lockAll()
        XCTAssertFalse(largeType.isOpen)
        await eventually { !controller.isVisible }
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(isDefined(controller))
    }

    @MainActor
    func testAccountsChangeWhilePromptOpenRestoresOrHidesPanel() async {
        let reprompt = WindowReprompt()
        let (vault, state, controller, actions) = makeWiredPanel(reprompt: reprompt)
        defer {
            reprompt.cancel()
            controller.hide()
        }
        vault.repromptItems = [ItemRef(accountId: "a1", cipherId: "1")]
        controller.show()
        await eventually { controller.panel.isKeyWindow }

        // A change without a lock: the prompt closes (no copy) and the panel gets the keyboard.
        let first = Task { await actions.copy(field: .password) }
        await eventually { reprompt.window?.isKeyWindow == true }
        XCTAssertTrue(controller.isVisible)
        vault.accountList.append(FakeVault.account("a2", email: "b@example.com", unlocked: true))
        state.refreshAccounts()
        await first.value
        XCTAssertFalse(reprompt.isOpen)
        await eventually { controller.panel.isKeyWindow }
        XCTAssertTrue(controller.isVisible)
        XCTAssertTrue(isDefined(controller))
        XCTAssertTrue(vault.recordedUses.isEmpty)

        // A lock: the prompt closes and the panel hides.
        let second = Task { await actions.copy(field: .password) }
        await eventually { reprompt.window?.isKeyWindow == true }
        state.lockAll()
        await second.value
        XCTAssertFalse(reprompt.isOpen)
        await eventually { !controller.isVisible }
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(isDefined(controller))
        XCTAssertTrue(vault.recordedUses.isEmpty)
    }

    // MARK: Touch ID reprompt (I-1)

    /// The panel and a real `RepromptPrompt`, wired like the app: the panel stays while the
    /// check runs and takes the keyboard back after a Touch ID grant.
    @MainActor
    private func makeTouchIDPanel(
        askPassword: @escaping @MainActor (FakeVault) -> Bool = { _ in false }
    ) -> (FakeVault, PanelController, ItemActions, RepromptPrompt, ControlledBiometric) {
        var settings = Settings()
        settings.touchIDEnabled = true
        let biometric = ControlledBiometric()
        let box = WeakBox<PanelController>()
        let vaultBox = WeakBox<FakeVault>()
        let prompt = RepromptPrompt(
            settings: { settings }, biometric: biometric,
            askPassword: { _ in vaultBox.value.map(askPassword) ?? false },
            onBiometricEnd: { box.value?.auxiliaryWindowDidClose(lostKey: false) })
        let (vault, _, controller, actions) = makeWiredPanel(reprompt: prompt)
        box.value = controller
        vaultBox.value = vault
        controller.isAuxiliaryBusy = { prompt.isOpen }
        vault.repromptItems = [ItemRef(accountId: "a1", cipherId: "1")]
        biometric.onSuccess = { [weak vault] in vault?.grant(accountId: "a1") }
        return (vault, controller, actions, prompt, biometric)
    }

    @MainActor
    func testResignKeyDuringRepromptKeepsPanel() async {
        let (_, controller, actions, prompt, biometric) = makeTouchIDPanel()
        defer {
            prompt.cancel()
            controller.hide()
        }
        let item = ItemRef(accountId: "a1", cipherId: "1")
        controller.show()
        await eventually { controller.panel.isKeyWindow }

        let reveal = Task { await actions.toggleReveal(field: .password, item: item) }
        await eventually { biometric.started }
        // The system Touch ID dialog takes the keyboard. It is not a window of this app.
        controller.keyWindowProvider = { nil }
        let dialog = makeOwnWindow()
        defer { dialog.orderOut(nil) }
        await eventually { dialog.isKeyWindow }
        try? await Task.sleep(for: .milliseconds(150))
        XCTAssertTrue(controller.isVisible, "The panel stays while the check runs")
        XCTAssertFalse(biometric.sawCancel, "The check is not cancelled")

        // The dialog goes and Touch ID gives the grant: the panel takes the keyboard back.
        dialog.orderOut(nil)
        controller.keyWindowProvider = { NSApp.keyWindow }
        biometric.finish(true)
        await reveal.value
        XCTAssertEqual(controller.content.revealed[.password], "test-pass")
        await eventually { controller.panel.isKeyWindow }
        XCTAssertTrue(controller.isVisible)
    }

    @MainActor
    func testBiometricSystemCancelFallsBackToPassword() async {
        var asked = 0
        let (_, controller, actions, prompt, biometric) = makeTouchIDPanel { vault in
            asked += 1
            vault.grant(accountId: "a1")
            return true
        }
        defer {
            prompt.cancel()
            controller.hide()
        }
        let item = ItemRef(accountId: "a1", cipherId: "1")
        controller.show()
        await eventually { controller.panel.isKeyWindow }

        let reveal = Task { await actions.toggleReveal(field: .password, item: item) }
        await eventually { biometric.started }
        controller.keyWindowProvider = { nil }
        let dialog = makeOwnWindow()
        await eventually { dialog.isKeyWindow }
        try? await Task.sleep(for: .milliseconds(150))
        dialog.orderOut(nil)
        controller.keyWindowProvider = { NSApp.keyWindow }

        // The system cancels the Touch ID dialog: the master password is asked.
        biometric.finish(false)
        await reveal.value
        XCTAssertEqual(asked, 1, "The password prompt follows")
        XCTAssertEqual(controller.content.revealed[.password], "test-pass")
        XCTAssertTrue(controller.isVisible)
    }

    // MARK: Idle timeout (M-1)

    @MainActor
    func testPanelShowAfterTimeoutLocksInsteadOfTouch() {
        let (vault, state) = makeReadyState()
        let controller = PanelController(appState: state, contextReader: FakeContextReader())
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        controller.content.query = "item"
        let monitor = LockMonitor(
            appState: state, searchModel: controller.content, clock: ManualClock(),
            workspaceCenter: NotificationCenter(), distributedCenter: NotificationCenter())
        controller.idleCheck = { monitor.tick() }
        defer { controller.hide() }
        // The idle timeout ended before the next 30 s tick.
        vault.timeouts = [TimedOut(accountId: "a1", logOut: false)]

        controller.show()

        XCTAssertEqual(vault.idleCalls, ["tick", "touch"], "The check runs before the timers restart")
        XCTAssertFalse(state.anyUnlocked, "The account locks")
        XCTAssertEqual(controller.content.state, .allLocked(state.accounts))
    }

    @MainActor
    func testArrowKeysAndEnterWorkWhileSearchFieldHasFocus() throws {
        let (_, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        let panel = controller.panel
        XCTAssertTrue(waitUntil { (panel.firstResponder as? NSTextView)?.delegate is NSTextField })
        let editor = try XCTUnwrap(panel.firstResponder as? NSTextView)
        var copies: [FieldKey] = []
        controller.content.onCopy = { _, field in copies.append(field) }

        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        XCTAssertEqual(controller.content.selection, 1)
        editor.doCommand(by: #selector(NSResponder.moveUp(_:)))
        XCTAssertEqual(controller.content.selection, 0)
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        XCTAssertEqual(copies, [.password])
        // The field keeps the keyboard.
        XCTAssertTrue(panel.firstResponder === editor)

        // → at the end of the text moves to the detail, ← comes back.
        // Plan 6: the field holds the typed query, so the caret goes to its end first.
        editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
        editor.doCommand(by: #selector(NSResponder.moveRight(_:)))
        XCTAssertEqual(controller.content.focus, .detail)
        editor.doCommand(by: #selector(NSResponder.moveLeft(_:)))
        XCTAssertEqual(controller.content.focus, .list)
    }

    @MainActor
    func testCommandShortcutReachesModel() throws {
        let (_, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        var copies: [FieldKey] = []
        controller.content.onCopy = { _, field in copies.append(field) }
        let event = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command, .shift], timestamp: 0,
            windowNumber: controller.panel.windowNumber, context: nil,
            characters: "C", charactersIgnoringModifiers: "C", isARepeat: false, keyCode: 8))
        XCTAssertTrue(controller.panel.performKeyEquivalent(with: event))
        XCTAssertEqual(copies, [.password])
    }

    @MainActor
    func testHideClearsRevealedValues() {
        let (_, controller) = makeReadyController()
        controller.show()
        controller.content.revealed[.password] = "test-value"
        controller.hide()
        XCTAssertTrue(controller.content.revealed.isEmpty)
    }

    @MainActor
    private func commandKey(
        _ characters: String, keyCode: UInt16, _ panel: NSWindow,
        modifiers: NSEvent.ModifierFlags = [.command]
    ) throws -> NSEvent {
        try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
            windowNumber: panel.windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false,
            keyCode: keyCode))
    }

    /// Shows a ready panel whose edit commands go to a spy (no pasteboard is touched).
    @MainActor
    private func showWithEditSpy() throws -> (
        PanelController, NSTextView, () -> [EditCommand], () -> [FieldKey]
    ) {
        let (_, controller) = makeReadyController()
        controller.show()
        let panel = controller.panel
        XCTAssertTrue(waitUntil { (panel.firstResponder as? NSTextView)?.delegate is NSTextField })
        let editor = try XCTUnwrap(panel.firstResponder as? NSTextView)
        var commands: [EditCommand] = []
        panel.performEdit = { command, target in
            // The command goes to the search field's editor.
            XCTAssertTrue(target === editor)
            commands.append(command)
        }
        var copies: [FieldKey] = []
        controller.content.onCopy = { _, field in copies.append(field) }
        return (controller, editor, { commands }, { copies })
    }

    @MainActor
    func testCmdCWithSelectionCopiesText() throws {
        let (controller, editor, commands, copies) = try showWithEditSpy()
        defer { controller.hide() }
        let panel = controller.panel
        editor.insertText("Item", replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertTrue(waitUntil { controller.content.query == "Item" })
        XCTAssertNotNil(controller.content.selectedRow)

        // Text is selected: ⌘C copies the text, the item action does not run.
        editor.setSelectedRange(NSRange(location: 0, length: 4))
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("c", keyCode: 8, panel)))
        XCTAssertEqual(commands(), [.copy])
        XCTAssertEqual(copies(), [])

        // No text selection: ⌘C runs the item action.
        editor.setSelectedRange(NSRange(location: 4, length: 0))
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("c", keyCode: 8, panel)))
        XCTAssertEqual(commands(), [.copy])
        XCTAssertEqual(copies(), [.username])
    }

    @MainActor
    func testCmdVPastesIntoField() throws {
        let (controller, _, commands, copies) = try showWithEditSpy()
        defer { controller.hide() }
        let panel = controller.panel
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("v", keyCode: 9, panel)))
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("x", keyCode: 7, panel)))
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("a", keyCode: 0, panel)))
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("z", keyCode: 6, panel)))
        XCTAssertTrue(panel.performKeyEquivalent(
            with: try commandKey("Z", keyCode: 6, panel, modifiers: [.command, .shift])))
        XCTAssertEqual(commands(), [.paste, .cut, .selectAll, .undo, .redo])
        XCTAssertEqual(copies(), [])
        // ⇧⌘C is not an edit command: it still copies the password.
        XCTAssertTrue(panel.performKeyEquivalent(
            with: try commandKey("C", keyCode: 8, panel, modifiers: [.command, .shift])))
        XCTAssertEqual(commands(), [.paste, .cut, .selectAll, .undo, .redo])
        XCTAssertEqual(copies(), [.password])
    }

    @MainActor
    func testShowDoesNotActivateApp() throws {
        // The app that is frontmost stays frontmost: the panel takes the keyboard only.
        // (`NSApp.isActive` turns true while a non-activating panel is key, so the test
        // reads the frontmost app of the system instead.)
        let (_, controller) = makeController()
        let frontBefore = NSWorkspace.shared.frontmostApplication?.processIdentifier
        if frontBefore == ProcessInfo.processInfo.processIdentifier {
            throw XCTSkip("The test host is the frontmost app: the test cannot show a change.")
        }
        controller.show()
        defer { controller.hide() }
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertTrue(controller.panel.isKeyWindow)
        XCTAssertEqual(NSWorkspace.shared.frontmostApplication?.processIdentifier, frontBefore)
    }
}

/// A non-activating window that takes the keyboard, like an own window of the app.
@MainActor
private func makeOwnWindow() -> NSPanel {
    let window = NSPanel(
        contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
        styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.makeKeyAndOrderFront(nil)
    return window
}

/// A large type presenter with a real key window (no value is drawn).
@MainActor
final class WindowLargeType: LargeTypePresenting {
    private(set) var window: NSPanel?
    var isOpen: Bool { window != nil }
    func show(_ value: String) { window = makeOwnWindow() }
    func close() {
        window?.orderOut(nil)
        window = nil
    }
}

/// A reprompt presenter with a real key window. It waits until it is cancelled.
@MainActor
final class WindowReprompt: RepromptPresenting {
    private(set) var window: NSPanel?
    private var continuation: CheckedContinuation<RepromptOutcome, Never>?
    var isOpen: Bool { window != nil }

    func confirm(accountId: String) async -> RepromptOutcome {
        await withCheckedContinuation { continuation in
            self.continuation = continuation
            window = makeOwnWindow()
        }
    }

    func cancel() {
        window?.orderOut(nil)
        window = nil
        continuation?.resume(returning: .interrupted)
        continuation = nil
    }
}

/// Holds a reference weakly (closures made before the object exists).
@MainActor
final class WeakBox<Value: AnyObject> {
    weak var value: Value?
}

/// A Touch ID check that ends when the test calls `finish`, or when it is cancelled.
@MainActor
final class ControlledBiometric: BiometricVerifier {
    private(set) var started = false
    private(set) var sawCancel = false
    /// Runs before a `true` answer (the fake vault records the grant).
    var onSuccess: () -> Void = {}
    private var result: Bool?

    func finish(_ verified: Bool) { result = verified }

    func verify(account: String) async -> Bool {
        started = true
        while result == nil {
            if Task.isCancelled {
                sawCancel = true
                return false
            }
            try? await Task.sleep(for: .milliseconds(5))
        }
        if result == true { onSuccess() }
        return result ?? false
    }
}

// MARK: Context (Plan 4 Task 3)

extension PanelControllerTests {
    private static let mail = FillTarget(
        pid: 4242, bundleId: "com.example.mail", appName: "Example Mail", browser: nil)
    private static let chrome = FillTarget(
        pid: 4343, bundleId: "com.google.Chrome", appName: "Google Chrome", browser: .chromium)

    /// The first search of a show carries the app context. An app that is not a browser
    /// has no page to read.
    @MainActor
    func testShowPassesAppContextFirst() {
        let (vault, state) = makeReadyState()
        let reader = FakeContextReader(target: Self.mail)
        let controller = PanelController(appState: state, contextReader: reader)
        let before = vault.searchContexts.count

        controller.show()
        XCTAssertGreaterThan(vault.searchContexts.count, before)
        XCTAssertEqual(
            vault.searchContexts[before],
            SearchContext(url: nil, appBundleId: "com.example.mail", appName: "Example Mail"))
        XCTAssertEqual(controller.content.target, Self.mail)
        XCTAssertTrue(reader.pageURLRequests.isEmpty)
        controller.hide()
    }

    /// A browser: the panel shows at once with the app context, then the page URL arrives
    /// and the untouched list is searched again with it.
    @MainActor
    func testShowReadsPageURLOfBrowser() {
        let (vault, state) = makeReadyState()
        let reader = FakeContextReader(
            target: Self.chrome, url: URL(string: "https://github.com/login"))
        let controller = PanelController(appState: state, contextReader: reader)
        let before = vault.searchContexts.count

        controller.show()
        XCTAssertTrue(controller.isVisible)
        XCTAssertEqual(
            vault.searchContexts[before],
            SearchContext(url: nil, appBundleId: "com.google.Chrome", appName: "Google Chrome"))
        XCTAssertTrue(waitUntil {
            vault.searchContexts.last
                == SearchContext(
                    url: "https://github.com/login", appBundleId: "com.google.Chrome",
                    appName: "Google Chrome")
        })
        XCTAssertEqual(reader.pageURLRequests, [Self.chrome])
        XCTAssertEqual(controller.content.pageURL, URL(string: "https://github.com/login"))
        controller.hide()
        XCTAssertNil(controller.content.pageURL)
    }

    /// The frontmost app is QuickVault itself (the real reader): the search has no context.
    @MainActor
    func testOwnAppIsNoTarget() {
        let (vault, state) = makeReadyState()
        let reader = SystemContextReader(frontmostApp: { NSRunningApplication.current })
        let controller = PanelController(appState: state, contextReader: reader)
        let before = vault.searchContexts.count

        controller.show()
        XCTAssertGreaterThan(vault.searchContexts.count, before)
        XCTAssertNil(vault.searchContexts[before])
        XCTAssertNil(controller.content.target)
        controller.hide()
    }
}
