import Foundation
import Sparkle

/// What the menu and the settings need from the updater. `SparkleUpdater` in the app, a
/// fake in the tests.
@MainActor
protocol AppUpdating: AnyObject {
    /// False while a check or an install runs.
    var canCheckForUpdates: Bool { get }
    var automaticallyChecks: Bool { get set }
    /// Starts a check and shows Sparkle's own windows.
    func checkForUpdates()
}

/// A feed address for tests. Only a loopback address is valid, so a changed default can
/// never send the app to a remote server.
enum FeedOverride {
    /// The `UserDefaults` key that holds the address.
    static let defaultsKey = "QVUpdateFeedOverride"

    /// The URL for `value`, or `nil` if the scheme is not `http` or `https`, or if the host
    /// is not `127.0.0.1` or `localhost`.
    static func url(from value: String?) -> URL? {
        guard let value, !value.isEmpty, let url = URL(string: value),
              let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
              let host = url.host?.lowercased(), host == "127.0.0.1" || host == "localhost"
        else { return nil }
        return url
    }
}

/// Picks the feed address. A valid loopback override wins. Otherwise the address is the one
/// from the app's Info.plist. Sparkle does not read `SUFeedURL` from the user defaults then,
/// because the delegate value wins over them.
enum FeedResolver {
    static func feed(defaults: UserDefaults, bundledFeed: String?) -> String? {
        FeedOverride.url(from: defaults.string(forKey: FeedOverride.defaultsKey))?.absoluteString
            ?? bundledFeed
    }
}

/// Sparkle 2 behind `AppUpdating`.
///
/// - Sparkle checks the EdDSA signature of each update with `SUPublicEDKey`.
/// - The feed is `SUFeedURL`, unless `FeedOverride` accepts the `QVUpdateFeedOverride`
///   default.
/// - Sparkle sends no system profile (`SUEnableSystemProfiling` is `NO`).
@MainActor
final class SparkleUpdater: NSObject, AppUpdating, SPUUpdaterDelegate {
    private var controller: SPUStandardUpdaterController?
    nonisolated(unsafe) private let defaults: UserDefaults
    /// `SUFeedURL` of the Info.plist, read once at start-up.
    nonisolated private let bundledFeed: String?

    /// Starts Sparkle. Call it once, from the main thread, at start-up.
    init(bundle: Bundle = .main, defaults: UserDefaults = .standard) {
        self.defaults = defaults
        bundledFeed = bundle.object(forInfoDictionaryKey: "SUFeedURL") as? String
        super.init()
        controller = SPUStandardUpdaterController(
            startingUpdater: true, updaterDelegate: self, userDriverDelegate: nil)
    }

    var canCheckForUpdates: Bool { controller?.updater.canCheckForUpdates ?? false }

    var automaticallyChecks: Bool {
        get { controller?.updater.automaticallyChecksForUpdates ?? false }
        set { controller?.updater.automaticallyChecksForUpdates = newValue }
    }

    func checkForUpdates() { controller?.checkForUpdates(nil) }

    // MARK: SPUUpdaterDelegate

    /// Sparkle calls this on the main thread. It reads constants and `UserDefaults` only, so it
    /// needs no actor.
    nonisolated func feedURLString(for updater: SPUUpdater) -> String? {
        FeedResolver.feed(defaults: defaults, bundledFeed: bundledFeed)
    }
}

/// Makes the updater for the running app.
enum AppUpdaterFactory {
    /// `nil` under XCTest, and while `SUPublicEDKey` is empty: an update without a key is
    /// never accepted, so Sparkle does not start.
    @MainActor
    static func make(bundle: Bundle = .main, isRunningUnitTests: Bool) -> (any AppUpdating)? {
        guard !isRunningUnitTests else { return nil }
        let key = (bundle.object(forInfoDictionaryKey: "SUPublicEDKey") as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !key.isEmpty else { return nil }
        return SparkleUpdater()
    }
}
