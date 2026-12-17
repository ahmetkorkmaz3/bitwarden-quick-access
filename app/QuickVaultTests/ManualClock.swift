@testable import QuickVault

/// A clock the test moves by hand. `advance(by:)` runs the due actions in time order.
@MainActor
final class ManualClock: ClockProtocol {
    private final class Entry: ScheduledAction {
        let due: Duration
        let action: @MainActor () -> Void
        var isCancelled = false

        init(due: Duration, action: @escaping @MainActor () -> Void) {
            self.due = due
            self.action = action
        }

        func cancel() { isCancelled = true }
    }

    private(set) var now: Duration = .zero
    private var entries: [Entry] = []

    /// The scheduled actions that have not run and are not cancelled.
    var pendingCount: Int { entries.filter { !$0.isCancelled }.count }

    func schedule(after delay: Duration, _ action: @escaping @MainActor () -> Void) -> any ScheduledAction {
        let entry = Entry(due: now + delay, action: action)
        entries.append(entry)
        return entry
    }

    func advance(by duration: Duration) {
        let target = now + duration
        while true {
            entries.removeAll(where: \.isCancelled)
            guard let next = entries.filter({ $0.due <= target }).min(by: { $0.due < $1.due }) else { break }
            entries.removeAll { $0 === next }
            now = next.due
            next.action()
        }
        now = target
    }
}
