import Foundation
import os

/// A running measurement from `Perf.begin`.
struct PerfToken {
    fileprivate let name: StaticString
    fileprivate let start: UInt64
}

/// Timing log (spec 8 targets). Each line is the measurement name and the milliseconds,
/// for example `PanelShow 12 ms`, and nothing else: no item data, no URL, no account.
/// Read it with `log stream --predicate 'subsystem == "org.quickvault.QuickVault" and category == "perf"'`.
enum Perf {
    private static let logger = Logger(subsystem: "org.quickvault.QuickVault", category: "perf")

    /// The log text: the name and the rounded milliseconds.
    static func message(name: String, milliseconds: Int) -> String {
        "\(name) \(milliseconds) ms"
    }

    /// Nanoseconds as whole milliseconds, rounded.
    static func milliseconds(nanoseconds: UInt64) -> Int {
        Int((nanoseconds + 500_000) / 1_000_000)
    }

    static func begin(_ name: StaticString) -> PerfToken {
        PerfToken(name: name, start: DispatchTime.now().uptimeNanoseconds)
    }

    static func end(_ token: PerfToken) {
        let elapsed = DispatchTime.now().uptimeNanoseconds &- token.start
        let text = message(name: token.name.description, milliseconds: milliseconds(nanoseconds: elapsed))
        logger.notice("\(text, privacy: .public)")
    }

    /// Runs `body` and logs how long it took.
    static func measure<T>(_ name: StaticString, _ body: () throws -> T) rethrows -> T {
        let token = begin(name)
        defer { end(token) }
        return try body()
    }
}
