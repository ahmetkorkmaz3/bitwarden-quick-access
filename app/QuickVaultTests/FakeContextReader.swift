import Foundation
@testable import QuickVault

/// A `ContextReading` for the tests: a fixed target and a page URL the test gives.
@MainActor
final class FakeContextReader: ContextReading {
    var target: FillTarget?
    /// What `pageURL(for:)` returns.
    var url: URL?
    private(set) var frontmostCalls = 0
    private(set) var pageURLRequests: [FillTarget] = []

    init(target: FillTarget? = nil, url: URL? = nil) {
        self.target = target
        self.url = url
    }

    func frontmostTarget() -> FillTarget? {
        frontmostCalls += 1
        return target
    }

    func pageURL(for target: FillTarget) async -> URL? {
        pageURLRequests.append(target)
        return url
    }
}
