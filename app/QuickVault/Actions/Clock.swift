import Foundation

/// Work that a clock runs later. `cancel()` stops it if it has not run yet.
@MainActor
protocol ScheduledAction: AnyObject {
    func cancel()
}

/// Runs work after a delay on the main actor. The app uses `SystemClock`; the tests use a
/// clock they move by hand, so no test waits for real time.
@MainActor
protocol ClockProtocol: AnyObject {
    /// Runs `action` once after `delay`, unless the returned action is cancelled first.
    func schedule(after delay: Duration, _ action: @escaping @MainActor () -> Void) -> any ScheduledAction
}

/// The real clock: one sleeping `Task` per scheduled action. Nothing runs when nothing is
/// scheduled (idle CPU about 0%).
@MainActor
final class SystemClock: ClockProtocol {
    private final class TaskAction: ScheduledAction {
        let task: Task<Void, Never>
        init(task: Task<Void, Never>) { self.task = task }
        func cancel() { task.cancel() }
    }

    func schedule(after delay: Duration, _ action: @escaping @MainActor () -> Void) -> any ScheduledAction {
        TaskAction(task: Task { @MainActor in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            action()
        })
    }
}
