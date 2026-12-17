import QuickVaultCore
import XCTest
@testable import QuickVault

@MainActor
final class FillPlanTests: XCTestCase {
    private let values: [FieldKey: String] = [.username: "user-test", .password: "pass-test", .totp: "123456"]
    private let pid: pid_t = 4242

    // MARK: - FillPlan.steps

    func testLoginFillsUsernameTabPassword() {
        let expected: [FillStep] = [.text(.username), .key(.tab), .text(.password)]
        XCTAssertEqual(FillPlan.steps(mode: .login, focused: .text, hasUsername: true), expected)
        XCTAssertEqual(FillPlan.steps(mode: .login, focused: .unknown, hasUsername: true), expected)
    }

    func testSecureFieldGetsPasswordOnly() {
        XCTAssertEqual(FillPlan.steps(mode: .login, focused: .secure, hasUsername: true), [.text(.password)])
        XCTAssertEqual(
            FillPlan.steps(mode: .loginAndSubmit, focused: .secure, hasUsername: true),
            [.text(.password), .key(.returnKey)]
        )
    }

    func testNoUsernameNeedsPasswordField() {
        XCTAssertNil(FillPlan.steps(mode: .login, focused: .text, hasUsername: false))
        XCTAssertNil(FillPlan.steps(mode: .login, focused: .unknown, hasUsername: false))
        XCTAssertNil(FillPlan.steps(mode: .loginAndSubmit, focused: .text, hasUsername: false))
        XCTAssertEqual(FillPlan.steps(mode: .login, focused: .secure, hasUsername: false), [.text(.password)])
    }

    func testSubmitAddsReturn() {
        let steps = FillPlan.steps(mode: .loginAndSubmit, focused: .text, hasUsername: true)
        XCTAssertEqual(steps, [.text(.username), .key(.tab), .text(.password), .key(.returnKey)])
        XCTAssertEqual(steps?.last, .key(.returnKey))
    }

    func testTotpMode() {
        for focused in [FocusedField.secure, .text, .unknown] {
            for hasUsername in [true, false] {
                XCTAssertEqual(
                    FillPlan.steps(mode: .totp, focused: focused, hasUsername: hasUsername),
                    [.text(.totp)],
                    "\(focused) \(hasUsername)"
                )
            }
        }
    }

    // MARK: - runFill

    func testSecureInputStopsBeforeTyping() {
        let driver = FakeFillDriver()
        driver.secureInputOn = true
        let steps: [FillStep] = [.text(.username), .key(.tab), .text(.password)]
        for browser in [true, false] {
            XCTAssertThrowsError(
                try runFill(steps: steps, values: values, pid: pid, browser: browser, driver: driver)
            ) { error in
                XCTAssertEqual(error as? FillError, .secureInput)
            }
        }
        XCTAssertFalse(driver.sentAnything, "\(driver.calls)")
    }

    /// The target app itself turns on secure keyboard entry in a password field (Chrome
    /// does): its own secure input does not block typing into it.
    func testSecureInputOfTheTargetDoesNotBlock() throws {
        let driver = FakeFillDriver()
        driver.secureInputOn = true
        driver.secureInputOwner = pid
        try runFill(steps: [.text(.password)], values: values, pid: pid, browser: true, driver: driver)
        XCTAssertEqual(driver.calls, [.type("pass-test")])
    }

    /// Secure input of an unknown or other app still blocks.
    func testSecureInputOfAnotherAppBlocks() {
        for owner in [pid_t?.none, pid + 1] {
            let driver = FakeFillDriver()
            driver.secureInputOn = true
            driver.secureInputOwner = owner
            XCTAssertThrowsError(
                try runFill(steps: [.text(.password)], values: values, pid: pid, browser: true, driver: driver)
            ) { error in
                XCTAssertEqual(error as? FillError, .secureInput)
            }
            XCTAssertFalse(driver.sentAnything)
        }
    }

    func testBrowserAlwaysTypes() throws {
        let driver = FakeFillDriver()
        driver.setValueResult = true
        try runFill(
            steps: [.text(.username), .key(.tab), .text(.password), .key(.returnKey)],
            values: values, pid: pid, browser: true, driver: driver
        )
        XCTAssertEqual(driver.calls, [
            .type("user-test"), .press(.tab), .secureFocus, .type("pass-test"), .press(.returnKey),
        ])
    }

    /// Two-step pages (the username first, the password on a later page): the Tab does not
    /// reach a password field. The password is not typed, and the fill says why.
    func testPasswordAfterTabNeedsPasswordField() {
        for browser in [true, false] {
            let driver = FakeFillDriver()
            driver.setValueResult = true
            driver.secureAfterTab = false
            XCTAssertThrowsError(
                try runFill(
                    steps: [.text(.username), .key(.tab), .text(.password), .key(.returnKey)],
                    values: values, pid: pid, browser: browser, driver: driver
                )
            ) { error in
                XCTAssertEqual(error as? FillError, .usernameOnly)
            }
            XCTAssertFalse(driver.calls.contains(.type("pass-test")), "\(driver.calls)")
            XCTAssertFalse(driver.calls.contains(.setValue("pass-test")), "\(driver.calls)")
            XCTAssertFalse(driver.calls.contains(.press(.returnKey)), "\(driver.calls)")
        }
    }

    /// A password step with no Tab before it (the focus was a password field) needs no check.
    func testPasswordWithoutTabSkipsTheCheck() throws {
        let driver = FakeFillDriver()
        driver.secureAfterTab = false
        try runFill(steps: [.text(.password)], values: values, pid: pid, browser: true, driver: driver)
        XCTAssertEqual(driver.calls, [.type("pass-test")])
    }

    func testNativeTriesAccessibilityFirst() throws {
        let set = FakeFillDriver()
        set.setValueResult = true
        try runFill(
            steps: [.text(.username), .key(.tab), .text(.password)],
            values: values, pid: pid, browser: false, driver: set
        )
        // After the Tab, the password is typed: the Tab event is posted asynchronously, so
        // an Accessibility set could still reach the username field.
        XCTAssertEqual(set.calls, [.setValue("user-test"), .press(.tab), .secureFocus, .type("pass-test")])
        XCTAssertEqual(set.pids, [pid])

        let fallback = FakeFillDriver()
        fallback.setValueResult = false
        try runFill(steps: [.text(.password)], values: values, pid: pid, browser: false, driver: fallback)
        XCTAssertEqual(fallback.calls, [.setValue("pass-test"), .type("pass-test")])
    }

    /// After any key step, no text step uses Accessibility: all events stay in one ordered stream.
    func testNoAccessibilitySetAfterKeyStep() throws {
        let driver = FakeFillDriver()
        driver.setValueResult = true
        try runFill(
            steps: [.text(.username), .key(.tab), .text(.password), .key(.returnKey)],
            values: values, pid: pid, browser: false, driver: driver
        )
        XCTAssertEqual(driver.calls, [
            .setValue("user-test"), .press(.tab), .secureFocus, .type("pass-test"), .press(.returnKey),
        ])
        if let firstPress = driver.calls.firstIndex(where: { if case .press = $0 { true } else { false } }) {
            let afterPress = driver.calls[firstPress...]
            XCTAssertFalse(afterPress.contains { if case .setValue = $0 { true } else { false } })
        }
    }

    /// A failed step stops the fill: the later steps do not run.
    func testFailedStepStopsLaterSteps() {
        let driver = FakeFillDriver()
        driver.failOnType = true
        XCTAssertThrowsError(
            try runFill(
                steps: [.text(.username), .key(.tab), .text(.password), .key(.returnKey)],
                values: values, pid: pid, browser: true, driver: driver
            )
        ) { error in
            XCTAssertEqual(error as? FillError, .typingFailed)
        }
        XCTAssertEqual(driver.calls, [.type("user-test")])
    }

    /// A missing value stops the fill before the first key: nothing is half-typed.
    func testMissingValueTypesNothing() {
        let driver = FakeFillDriver()
        XCTAssertThrowsError(
            try runFill(
                steps: [.text(.username), .key(.tab), .text(.password)],
                values: [.username: "user-test"], pid: pid, browser: true, driver: driver
            )
        ) { error in
            XCTAssertEqual(error as? FillError, .typingFailed)
        }
        XCTAssertEqual(driver.calls, [])
    }

    func testTotpRunTypesCode() throws {
        let driver = FakeFillDriver()
        try runFill(steps: [.text(.totp)], values: values, pid: pid, browser: true, driver: driver)
        XCTAssertEqual(driver.calls, [.type("123456")])
    }

    // MARK: - Messages

    func testEveryErrorHasItsOwnMessage() {
        let all: [FillError] = [
            .notTrusted, .secureInput, .targetChanged, .needsPasswordField, .typingFailed,
            .modifierHeld, .focusUnknown, .usernameOnly,
        ]
        for error in all {
            XCTAssertFalse(error.message.isEmpty, "\(error)")
        }
        XCTAssertEqual(Set(all.map(\.message)).count, all.count)
    }
}
