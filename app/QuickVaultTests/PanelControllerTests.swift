import AppKit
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
        XCTAssertFalse(controller.isVisible)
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

    @MainActor
    func testShowDoesNotActivateApp() {
        // The app that is frontmost stays frontmost: the panel takes the keyboard only.
        // (`NSApp.isActive` turns true while a non-activating panel is key, so the test
        // reads the frontmost app of the system instead.)
        let (_, controller) = makeController()
        let frontBefore = NSWorkspace.shared.frontmostApplication?.processIdentifier
        controller.show()
        defer { controller.hide() }
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertTrue(controller.panel.isKeyWindow)
        XCTAssertEqual(NSWorkspace.shared.frontmostApplication?.processIdentifier, frontBefore)
    }
}
