import Foundation
@testable import QuickVault

/// An updater that records the calls. No Sparkle, no network.
@MainActor
final class FakeUpdater: AppUpdating {
    var canCheckForUpdates = true
    var automaticallyChecks = false
    private(set) var checkCount = 0

    func checkForUpdates() { checkCount += 1 }
}
