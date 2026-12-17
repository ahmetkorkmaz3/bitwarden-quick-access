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
/// - While a clear is pending, an activity (`ProcessInfo.beginActivity`) keeps App Nap
///   from delaying it. The activity ends when the clear runs or is cancelled.
@MainActor
final class Clipboard {
    static let concealedType = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")

    private let pasteboard: NSPasteboard
    private let clock: any ClockProtocol
    private let activities: any ActivityProvider
    private var pendingClear: (any ScheduledAction)?
    /// The activity of the pending clear.
    private var activity: (any NSObjectProtocol)?
    /// The `changeCount` right after the last copy, while its clear is pending.
    private var copiedChangeCount: Int?

    init(
        pasteboard: NSPasteboard, clock: any ClockProtocol,
        activities: any ActivityProvider = ProcessInfoActivityProvider()
    ) {
        self.pasteboard = pasteboard
        self.clock = clock
        self.activities = activities
    }

    func copy(_ value: String, clearAfter: Duration) {
        cancelPending()
        pasteboard.clearContents()
        pasteboard.declareTypes([.string, Self.concealedType], owner: nil)
        pasteboard.setString(value, forType: .string)
        pasteboard.setData(Data(), forType: Self.concealedType)
        copiedChangeCount = pasteboard.changeCount
        activity = activities.begin(reason: "Clear the copied value from the clipboard")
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
        defer { cancelPending() }
        guard let copiedChangeCount, pasteboard.changeCount == copiedChangeCount else { return }
        pasteboard.clearContents()
    }

    /// Stops the pending clear (if any) and ends its activity.
    private func cancelPending() {
        pendingClear?.cancel()
        pendingClear = nil
        copiedChangeCount = nil
        if let activity {
            activities.end(activity)
            self.activity = nil
        }
    }
}

/// Starts and ends a process activity. The tests use a spy.
@MainActor
protocol ActivityProvider: AnyObject {
    func begin(reason: String) -> any NSObjectProtocol
    func end(_ activity: any NSObjectProtocol)
}

/// `ProcessInfo` activities: user initiated, the system may still sleep when idle.
@MainActor
final class ProcessInfoActivityProvider: ActivityProvider {
    func begin(reason: String) -> any NSObjectProtocol {
        ProcessInfo.processInfo.beginActivity(options: .userInitiatedAllowingIdleSystemSleep, reason: reason)
    }

    func end(_ activity: any NSObjectProtocol) {
        ProcessInfo.processInfo.endActivity(activity)
    }
}
