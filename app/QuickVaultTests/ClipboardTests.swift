import AppKit
import XCTest
@testable import QuickVault

/// Every test uses its own named pasteboard, never the user's general pasteboard.
@MainActor
final class ClipboardTests: XCTestCase {
    private let value = "test-secret-1"

    private func makeClipboard() -> (NSPasteboard, ManualClock, Clipboard) {
        let pasteboard = NSPasteboard(name: .init("qv-test-\(UUID().uuidString)"))
        let clock = ManualClock()
        return (pasteboard, clock, Clipboard(pasteboard: pasteboard, clock: clock))
    }

    func testCopyMarksConcealed() {
        let (pasteboard, _, clipboard) = makeClipboard()
        defer { pasteboard.releaseGlobally() }

        clipboard.copy(value, clearAfter: .seconds(90))

        XCTAssertEqual(pasteboard.string(forType: .string), value)
        let types = pasteboard.types ?? []
        XCTAssertTrue(types.contains(Clipboard.concealedType))
        XCTAssertEqual(Clipboard.concealedType.rawValue, "org.nspasteboard.ConcealedType")
        XCTAssertEqual(pasteboard.data(forType: Clipboard.concealedType), Data())
        // Concealed only (spec 7.5).
        XCTAssertFalse(types.contains(NSPasteboard.PasteboardType("org.nspasteboard.TransientType")))
    }

    func testClearAfterTimeout() {
        let (pasteboard, clock, clipboard) = makeClipboard()
        defer { pasteboard.releaseGlobally() }

        clipboard.copy(value, clearAfter: .seconds(90))
        clock.advance(by: .seconds(89))
        XCTAssertEqual(pasteboard.string(forType: .string), value)

        clock.advance(by: .seconds(1))
        XCTAssertNil(pasteboard.string(forType: .string))
        XCTAssertEqual(clock.pendingCount, 0)
    }

    func testClearKeepsForeignContent() {
        let (pasteboard, clock, clipboard) = makeClipboard()
        defer { pasteboard.releaseGlobally() }

        clipboard.copy(value, clearAfter: .seconds(30))
        // The user copies something else in another app.
        pasteboard.clearContents()
        pasteboard.setString("other text", forType: .string)

        clock.advance(by: .seconds(30))
        XCTAssertEqual(pasteboard.string(forType: .string), "other text")
    }

    func testNewCopyRestartsTimer() {
        let (pasteboard, clock, clipboard) = makeClipboard()
        defer { pasteboard.releaseGlobally() }

        clipboard.copy(value, clearAfter: .seconds(30))
        clock.advance(by: .seconds(20))
        clipboard.copy("test-secret-2", clearAfter: .seconds(30))
        clock.advance(by: .seconds(20))
        XCTAssertEqual(pasteboard.string(forType: .string), "test-secret-2")
        XCTAssertEqual(clock.pendingCount, 1)

        clock.advance(by: .seconds(10))
        XCTAssertNil(pasteboard.string(forType: .string))
    }

    /// A pending clear holds a process activity (no App Nap delay). It ends when the clear
    /// runs, when a new copy replaces it and at quit.
    func testPendingClearHoldsActivity() {
        let pasteboard = NSPasteboard(name: .init("qv-test-\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        let clock = ManualClock()
        let activities = SpyActivities()
        let clipboard = Clipboard(pasteboard: pasteboard, clock: clock, activities: activities)

        clipboard.copy(value, clearAfter: .seconds(30))
        XCTAssertEqual([activities.begun, activities.ended], [1, 0])
        clipboard.copy(value, clearAfter: .seconds(30))
        XCTAssertEqual([activities.begun, activities.ended], [2, 1])
        clock.advance(by: .seconds(30))
        XCTAssertEqual([activities.begun, activities.ended], [2, 2])

        // The content changed: the clear does nothing, but the activity still ends.
        clipboard.copy(value, clearAfter: .seconds(30))
        pasteboard.clearContents()
        clock.advance(by: .seconds(30))
        XCTAssertEqual([activities.begun, activities.ended], [3, 3])

        clipboard.copy(value, clearAfter: .seconds(30))
        clipboard.clearPendingNow()
        XCTAssertEqual([activities.begun, activities.ended], [4, 4])
        XCTAssertEqual(activities.reasons.first, "Clear the copied value from the clipboard")
    }

    func testPendingClearRunsOnQuit() {
        let (pasteboard, clock, clipboard) = makeClipboard()
        defer { pasteboard.releaseGlobally() }

        clipboard.copy(value, clearAfter: .seconds(90))
        clipboard.clearPendingNow()

        XCTAssertNil(pasteboard.string(forType: .string))
        XCTAssertEqual(clock.pendingCount, 0)

        // Nothing pending: a quit leaves foreign content alone.
        pasteboard.clearContents()
        pasteboard.setString("other text", forType: .string)
        clipboard.clearPendingNow()
        XCTAssertEqual(pasteboard.string(forType: .string), "other text")
    }
}

@MainActor
final class SpyActivities: ActivityProvider {
    private(set) var begun = 0
    private(set) var ended = 0
    private(set) var reasons: [String] = []

    func begin(reason: String) -> any NSObjectProtocol {
        begun += 1
        reasons.append(reason)
        return NSObject()
    }

    func end(_ activity: any NSObjectProtocol) { ended += 1 }
}
