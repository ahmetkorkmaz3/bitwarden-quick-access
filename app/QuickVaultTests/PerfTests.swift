import XCTest
@testable import QuickVault

final class PerfTests: XCTestCase {
    /// The perf log text is the measurement name and a number, nothing else.
    func testPerfNamesOnly() {
        XCTAssertEqual(Perf.message(name: "PanelShow", milliseconds: 12), "PanelShow 12 ms")
        XCTAssertEqual(Perf.message(name: "FillTotal", milliseconds: 0), "FillTotal 0 ms")
        XCTAssertEqual(Perf.milliseconds(nanoseconds: 12_400_000), 12)
        XCTAssertEqual(Perf.milliseconds(nanoseconds: 12_600_000), 13)
    }

    func testMeasureReturnsBodyResult() {
        XCTAssertEqual(Perf.measure("PanelShow") { 42 }, 42)
        let token = Perf.begin("FillTotal")
        Perf.end(token)
    }
}
