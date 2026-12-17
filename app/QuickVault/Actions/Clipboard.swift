import AppKit

/// Puts copied values on a pasteboard and clears them later.
///
/// - The value is written as `.string`, with the `org.nspasteboard.ConcealedType` marker
///   (empty data): clipboard managers do not keep it (spec 7.5).
/// - After `clearAfter` the pasteboard is cleared, but only if its `changeCount` is the one
///   of the copy: content that the user copied later stays.
/// - Only the last copy has a pending clear. `clearPendingNow()` runs it at once (the app
///   quits).
/// - The pasteboard is injected: the app passes `.general`, the tests a named pasteboard.
@MainActor
final class Clipboard {
    static let concealedType = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")

    private let pasteboard: NSPasteboard
    private let clock: any ClockProtocol
    private var pendingClear: (any ScheduledAction)?
    /// The `changeCount` right after the last copy, while its clear is pending.
    private var copiedChangeCount: Int?

    init(pasteboard: NSPasteboard, clock: any ClockProtocol) {
        self.pasteboard = pasteboard
        self.clock = clock
    }

    func copy(_ value: String, clearAfter: Duration) {
        pendingClear?.cancel()
        pasteboard.clearContents()
        pasteboard.declareTypes([.string, Self.concealedType], owner: nil)
        pasteboard.setString(value, forType: .string)
        pasteboard.setData(Data(), forType: Self.concealedType)
        copiedChangeCount = pasteboard.changeCount
        pendingClear = clock.schedule(after: clearAfter) { [weak self] in
            self?.clearIfUnchanged()
        }
    }

    /// Runs the pending clear now (`applicationWillTerminate`). Does nothing when no clear
    /// is pending.
    func clearPendingNow() {
        pendingClear?.cancel()
        clearIfUnchanged()
    }

    private func clearIfUnchanged() {
        defer {
            pendingClear = nil
            copiedChangeCount = nil
        }
        guard let copiedChangeCount, pasteboard.changeCount == copiedChangeCount else { return }
        pasteboard.clearContents()
    }
}
