import AppKit
import QuickVaultCore
import XCTest
@testable import QuickVault

final class PanelControllerTests: XCTestCase {
    @MainActor
    private func makeController() -> (FakeVault, PanelController) {
        let vault = FakeVault()
        let state = AppState(vault: vault, settings: Settings())
        return (vault, PanelController(appState: state))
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

        controller.panel.resignKey()
        // No window of this app takes the keyboard: the panel hides on the next turn.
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
        XCTAssertEqual(frame.size, NSSize(width: 760, height: 460))
        XCTAssertEqual(frame.midX, screen.frame.midX, accuracy: 1)
        XCTAssertEqual(screen.frame.maxY - frame.maxY, screen.frame.height * 0.2, accuracy: 1)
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
        let (_, controller) = makeController()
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

    @MainActor
    private func makeReadyController() -> (FakeVault, PanelController) {
        let vault = FakeVault(accounts: [FakeVault.account("a1", email: "a@example.com", unlocked: true)])
        vault.rows = ["1", "2"].map {
            ItemRow(
                item: ItemRef(accountId: "a1", cipherId: $0), accountLabel: "a@example.com",
                kind: .login, name: "Item \($0)", subtitle: nil, firstHost: nil,
                favorite: false, reprompt: false, hasTotp: false)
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
        return (vault, PanelController(appState: state))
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

        // → at the end of the (empty) text moves to the detail, ← comes back.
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
        XCTAssertEqual(copies, [.username])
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

    /// Runs `body` and puts the general pasteboard's text back afterwards.
    @MainActor
    private func withGeneralPasteboard(_ body: (NSPasteboard) throws -> Void) rethrows {
        let pasteboard = NSPasteboard.general
        let saved = pasteboard.string(forType: .string)
        defer {
            pasteboard.clearContents()
            if let saved { pasteboard.setString(saved, forType: .string) }
        }
        try body(pasteboard)
    }

    @MainActor
    func testCmdCWithSelectionCopiesText() throws {
        let (_, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        let panel = controller.panel
        XCTAssertTrue(waitUntil { (panel.firstResponder as? NSTextView)?.delegate is NSTextField })
        let editor = try XCTUnwrap(panel.firstResponder as? NSTextView)
        var copies: [FieldKey] = []
        controller.content.onCopy = { _, field in copies.append(field) }
        editor.insertText("Item", replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertTrue(waitUntil { controller.content.query == "Item" })
        XCTAssertNotNil(controller.content.selectedRow)

        try withGeneralPasteboard { pasteboard in
            pasteboard.clearContents()
            // ⌘A selects the query, then ⌘C copies it: no item action runs.
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("a", keyCode: 0, panel)))
            XCTAssertEqual(editor.selectedRange().length, 4)
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("c", keyCode: 8, panel)))
            XCTAssertEqual(pasteboard.string(forType: .string), "Item")
            XCTAssertEqual(copies, [])
        }

        // No text selection: ⌘C runs the item action.
        editor.setSelectedRange(NSRange(location: 4, length: 0))
        XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("c", keyCode: 8, panel)))
        XCTAssertEqual(copies, [.password])
    }

    @MainActor
    func testCmdVPastesIntoField() throws {
        let (_, controller) = makeReadyController()
        controller.show()
        defer { controller.hide() }
        let panel = controller.panel
        XCTAssertTrue(waitUntil { (panel.firstResponder as? NSTextView)?.delegate is NSTextField })
        try withGeneralPasteboard { pasteboard in
            pasteboard.clearContents()
            pasteboard.setString("github", forType: .string)
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("v", keyCode: 9, panel)))
            XCTAssertTrue(waitUntil { controller.content.query == "github" },
                          "query is \(controller.content.query)")
            // ⌘Z undoes the paste. (Without real key events the undo steps are not split,
            // so the test undoes one step only.)
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("z", keyCode: 6, panel)))
            XCTAssertTrue(waitUntil { controller.content.query.isEmpty },
                          "query is \(controller.content.query)")

            // ⌘A and ⌘X cut the text to the pasteboard.
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("v", keyCode: 9, panel)))
            XCTAssertTrue(waitUntil { controller.content.query == "github" })
            pasteboard.clearContents()
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("a", keyCode: 0, panel)))
            XCTAssertTrue(panel.performKeyEquivalent(with: try commandKey("x", keyCode: 7, panel)))
            XCTAssertTrue(waitUntil { controller.content.query.isEmpty })
            XCTAssertEqual(pasteboard.string(forType: .string), "github")
        }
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
