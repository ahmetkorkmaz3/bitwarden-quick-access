import Foundation
import QuickVaultCore
import XCTest
@testable import QuickVault

/// What the fake boxes of one test do, and what they saw. The boxes run `open` off the
/// main actor, but each test awaits one call at a time.
final class FakeKeyBoxControl: @unchecked Sendable {
    enum OpenResult {
        case succeed
        /// The user pressed Cancel.
        case cancel
        /// Any other failure (biometry changed, lockout, a broken entry).
        case fail
        /// Waits until the task is cancelled, then throws `cancelled`.
        case waitForCancel
    }

    var openResult: OpenResult = .succeed
    /// When set, a successful `open` returns its bytes in this buffer (no copy), so a test can
    /// check that `BiometricUnlock` zeroes the opened key.
    var openBuffer: UnsafeMutableRawBufferPointer?
    private(set) var openReasons: [String] = []
    private(set) var created: [(accountId: String, createdAt: Date)] = []

    func recordOpen(reason: String) { openReasons.append(reason) }
    func recordCreate(accountId: String, createdAt: Date) { created.append((accountId, createdAt)) }
}

/// A `KeyBox` with no Secure Enclave and no Touch ID. `seal` writes the bytes into a new
/// buffer (XOR with a fixed byte): it never keeps the `Data` it gets.
final class FakeKeyBox: KeyBox, @unchecked Sendable {
    private let control: FakeKeyBoxControl

    init(control: FakeKeyBoxControl) { self.control = control }

    func seal(_ data: Data) throws -> SealedKey {
        SealedKey(ephemeralPublicKey: Data(), ciphertext: Data(data.map { $0 ^ 0x5A }))
    }

    func open(_ sealed: SealedKey, reason: String) async throws -> Data {
        control.recordOpen(reason: reason)
        switch control.openResult {
        case .succeed:
            let bytes = sealed.ciphertext.map { $0 ^ 0x5A }
            if let buffer = control.openBuffer, let base = buffer.baseAddress {
                buffer.copyBytes(from: bytes)
                return Data(bytesNoCopy: base, count: bytes.count, deallocator: .none)
            }
            return Data(bytes)
        case .cancel:
            throw KeyBoxError.cancelled
        case .fail:
            throw KeyBoxError.failed
        case .waitForCancel:
            do {
                try await Task.sleep(for: .seconds(600))
            } catch {
                throw KeyBoxError.cancelled
            }
            throw KeyBoxError.failed
        }
    }
}

@MainActor
final class BiometricUnlockTests: XCTestCase {
    private static let keyBytes: [UInt8] = (0..<64).map { UInt8($0) }
    private static let start = Date(timeIntervalSince1970: 1_800_000_000)

    private var vault: FakeVault!
    private var settings = Settings()
    private var now = BiometricUnlockTests.start
    private var control: FakeKeyBoxControl!
    private weak var lastBox: FakeKeyBox?
    private var exportCalls = 0
    private var buffers: [UnsafeMutableRawBufferPointer] = []

    override func setUp() async throws {
        vault = FakeVault(accounts: [
            FakeVault.account("a1", email: "a@example.com", unlocked: false),
            FakeVault.account("a2", email: "b@example.com", unlocked: false),
        ])
        vault.exportUserKeyHandler = { [unowned self] _ in
            exportCalls += 1
            return Data(Self.keyBytes)
        }
        vault.acceptedUserKeys = ["a1": Self.keyBytes, "a2": Self.keyBytes]
        settings = Settings()
        settings.touchIDEnabled = true
        now = Self.start
        control = FakeKeyBoxControl()
        exportCalls = 0
    }

    override func tearDown() async throws {
        for buffer in buffers { buffer.deallocate() }
        buffers = []
    }

    private func makeUnlock() -> BiometricUnlock {
        BiometricUnlock(
            vault: vault,
            settings: { [unowned self] in settings },
            now: { [unowned self] in now },
            makeBox: { [unowned self] accountId, createdAt in
                control.recordCreate(accountId: accountId, createdAt: createdAt)
                let box = FakeKeyBox(control: control)
                lastBox = box
                return box
            })
    }

    private func makeBuffer(filledWith bytes: [UInt8]) -> UnsafeMutableRawBufferPointer {
        let buffer = UnsafeMutableRawBufferPointer.allocate(byteCount: bytes.count, alignment: 1)
        buffer.copyBytes(from: bytes)
        buffers.append(buffer)
        return buffer
    }

    // MARK: Brief tests

    func testEnrollThenUnlock() async {
        let unlock = makeUnlock()

        XCTAssertTrue(unlock.enroll(account: "a1"))
        XCTAssertTrue(unlock.hasEntry(account: "a1"))
        XCTAssertFalse(unlock.hasEntry(account: "a2"))
        XCTAssertEqual(control.created.map(\.accountId), ["a1"])
        XCTAssertEqual(control.created.first?.createdAt, Self.start)

        let outcome = await unlock.unlock(account: "a1")

        XCTAssertEqual(outcome, .unlocked)
        XCTAssertEqual(vault.unlockUserKeyCalls, ["a1"])
        XCTAssertTrue(vault.accounts().first { $0.id == "a1" }!.unlocked)
        XCTAssertEqual(control.openReasons.count, 1)
        XCTAssertFalse(control.openReasons[0].isEmpty)
        // The entry stays for the next unlock.
        XCTAssertTrue(unlock.hasEntry(account: "a1"))
    }

    func testExpiresAfter14Days() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")

        now = Self.start.addingTimeInterval(14 * 24 * 60 * 60 - 1)
        XCTAssertTrue(unlock.hasEntry(account: "a1"))

        now = Self.start.addingTimeInterval(14 * 24 * 60 * 60)
        let outcome = await unlock.unlock(account: "a1")

        XCTAssertEqual(outcome, .passwordRequired)
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
        XCTAssertTrue(control.openReasons.isEmpty, "An expired entry must not ask for Touch ID")
        XCTAssertTrue(vault.unlockUserKeyCalls.isEmpty)
        XCTAssertNil(lastBox, "The key box (Secure Enclave key) of the entry is released")
    }

    func testOpenFailureDeletesEntryAndAsksPassword() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")
        control.openResult = .fail

        let outcome = await unlock.unlock(account: "a1")

        XCTAssertEqual(outcome, .passwordRequired)
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
        XCTAssertTrue(vault.unlockUserKeyCalls.isEmpty)
        XCTAssertNil(lastBox, "The key box (Secure Enclave key) of the entry is released")

        // The next try does not ask for Touch ID again.
        let again = await unlock.unlock(account: "a1")
        XCTAssertEqual(again, .passwordRequired)
        XCTAssertEqual(control.openReasons.count, 1)
    }

    func testDisabledSettingRemovesEntries() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")
        unlock.enroll(account: "a2")

        settings.touchIDEnabled = false
        unlock.settingsDidChange(settings)

        XCTAssertFalse(unlock.hasEntry(account: "a1"))
        XCTAssertFalse(unlock.hasEntry(account: "a2"))
        XCTAssertNil(lastBox)

        // Off: no enrollment, the user key is not even exported.
        let exportsBefore = exportCalls
        XCTAssertFalse(unlock.enroll(account: "a1"))
        XCTAssertEqual(exportCalls, exportsBefore)
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
    }

    func testDisabledSettingRefusesUnlockWithoutNotification() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")

        settings.touchIDEnabled = false
        let outcome = await unlock.unlock(account: "a1")

        XCTAssertEqual(outcome, .passwordRequired)
        XCTAssertTrue(control.openReasons.isEmpty)
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
    }

    func testRawKeyBytesAreZeroedAfterSeal() async {
        let exported = makeBuffer(filledWith: Self.keyBytes)
        vault.exportUserKeyHandler = { _ in
            Data(bytesNoCopy: exported.baseAddress!, count: exported.count, deallocator: .none)
        }
        let unlock = makeUnlock()

        XCTAssertTrue(unlock.enroll(account: "a1"))

        XCTAssertTrue(exported.allSatisfy { $0 == 0 }, "The exported user key buffer is zeroed")
        // The sealed copy still opens to the right key.
        let outcome = await unlock.unlock(account: "a1")
        XCTAssertEqual(outcome, .unlocked)
    }

    func testRepromptUsesVerifyUserKey() async {
        vault.accountList = [FakeVault.account("a1", email: "a@example.com", unlocked: true)]
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")

        let verified = await unlock.verify(account: "a1")

        XCTAssertTrue(verified)
        XCTAssertEqual(vault.verifyUserKeyCalls, ["a1"])
        XCTAssertTrue(vault.unlockUserKeyCalls.isEmpty)
        XCTAssertTrue(vault.grantedAccounts.contains("a1"))

        // Through the reprompt: Touch ID answers, the password is not asked.
        let prompt = RepromptPrompt(
            settings: { [unowned self] in settings },
            biometric: unlock,
            askPassword: { _ in
                XCTFail("The password must not be asked")
                return false
            })
        let confirmed = await prompt.confirm(accountId: "a1")
        XCTAssertEqual(confirmed, .granted)
        XCTAssertEqual(vault.verifyUserKeyCalls, ["a1", "a1"])
    }

    // MARK: More cases

    func testUserCancelKeepsEntry() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")
        control.openResult = .cancel

        let outcome = await unlock.unlock(account: "a1")
        XCTAssertEqual(outcome, .cancelled)
        let verified = await unlock.verify(account: "a1")
        XCTAssertFalse(verified)

        XCTAssertTrue(unlock.hasEntry(account: "a1"))
        XCTAssertNotNil(lastBox)
        XCTAssertTrue(vault.unlockUserKeyCalls.isEmpty)
        XCTAssertTrue(vault.verifyUserKeyCalls.isEmpty)
    }

    func testOpenedKeyBufferIsZeroedAfterUnlock() async {
        let opened = makeBuffer(filledWith: [UInt8](repeating: 0xEE, count: Self.keyBytes.count))
        control.openBuffer = opened
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")

        let outcome = await unlock.unlock(account: "a1")

        XCTAssertEqual(outcome, .unlocked)
        XCTAssertTrue(opened.allSatisfy { $0 == 0 }, "The opened user key buffer is zeroed")
    }

    func testRejectedKeyDeletesEntry() async {
        vault.acceptedUserKeys["a1"] = [UInt8](repeating: 1, count: 64)
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")

        let outcome = await unlock.unlock(account: "a1")

        XCTAssertEqual(outcome, .passwordRequired)
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
    }

    func testVerifyWithoutEntryReturnsFalse() async {
        let unlock = makeUnlock()

        let verified = await unlock.verify(account: "a1")

        XCTAssertFalse(verified)
        XCTAssertTrue(control.openReasons.isEmpty)
        XCTAssertTrue(vault.verifyUserKeyCalls.isEmpty)
    }

    func testCancelledVerifyReturnsFalseAndKeepsEntry() async {
        vault.accountList = [FakeVault.account("a1", email: "a@example.com", unlocked: true)]
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")
        control.openResult = .waitForCancel

        let task = Task { @MainActor in await unlock.verify(account: "a1") }
        while control.openReasons.isEmpty { await Task.yield() }
        task.cancel()
        let verified = await task.value

        XCTAssertFalse(verified)
        XCTAssertTrue(unlock.hasEntry(account: "a1"))
        XCTAssertTrue(vault.verifyUserKeyCalls.isEmpty)
    }

    /// R18: one Touch ID prompt per account at a time. A second use while the first prompt
    /// is open does not prompt again.
    func testSecondConcurrentUseDoesNotPromptAgain() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")
        control.openResult = .waitForCancel

        let first = Task { @MainActor in await unlock.unlock(account: "a1") }
        while control.openReasons.isEmpty { await Task.yield() }

        // In tasks, so a regression (a second prompt that waits) fails instead of hanging.
        let second = Task { @MainActor in await unlock.unlock(account: "a1") }
        let verified = Task { @MainActor in await unlock.verify(account: "a1") }
        for _ in 0..<50 { await Task.yield() }

        XCTAssertEqual(control.openReasons.count, 1, "One prompt only")
        first.cancel()
        second.cancel()
        verified.cancel()
        let secondOutcome = await second.value
        let verifiedOutcome = await verified.value
        _ = await first.value

        XCTAssertEqual(secondOutcome, .cancelled)
        XCTAssertFalse(verifiedOutcome)
        XCTAssertTrue(unlock.hasEntry(account: "a1"))

        // The first use is over: a new use prompts again.
        control.openResult = .succeed
        let again = await unlock.unlock(account: "a1")
        XCTAssertEqual(again, .unlocked)
        XCTAssertEqual(control.openReasons.count, 2)
    }

    func testRemoveAccountReleasesBox() {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")

        unlock.remove(account: "a1")

        XCTAssertFalse(unlock.hasEntry(account: "a1"))
        XCTAssertNil(lastBox)
    }

    func testEnrollAgainRestartsTheLifetime() async {
        let unlock = makeUnlock()
        unlock.enroll(account: "a1")
        now = Self.start.addingTimeInterval(10 * 24 * 60 * 60)
        unlock.enroll(account: "a1")

        now = Self.start.addingTimeInterval(20 * 24 * 60 * 60)

        XCTAssertTrue(unlock.hasEntry(account: "a1"))
        XCTAssertEqual(control.created.count, 2, "Each enrollment makes a new key")
    }

    func testExportFailureMakesNoEntry() {
        vault.exportUserKeyHandler = nil  // exportUserKey throws `locked`
        let unlock = makeUnlock()

        XCTAssertFalse(unlock.enroll(account: "a1"))
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
    }

    func testBoxCreationFailureMakesNoEntry() {
        let unlock = BiometricUnlock(
            vault: vault, settings: { [unowned self] in settings }, now: { [unowned self] in now },
            makeBox: { _, _ in throw KeyBoxError.unavailable })

        XCTAssertFalse(unlock.enroll(account: "a1"))
        XCTAssertFalse(unlock.hasEntry(account: "a1"))
    }
}
