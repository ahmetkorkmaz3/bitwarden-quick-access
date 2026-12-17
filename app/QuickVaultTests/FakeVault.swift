import Foundation
import QuickVaultCore
@testable import QuickVault

/// An in-memory `VaultAPI` for the tests. It holds no real item data and makes no network
/// calls. Each call is counted so a test can check what the app asked for.
@MainActor
final class FakeVault: VaultAPI {
    var accountList: [AccountView]
    var rows: [ItemRow] = []
    /// The details `item(_:)` returns. A missing item throws `unknownItem`.
    var details: [ItemRef: ItemDetail] = [:]
    /// The values `reveal` returns. A missing value throws `unknownItem`.
    var fieldValues: [ItemRef: [FieldKey: String]] = [:]

    struct RevealRequest: Equatable {
        let item: ItemRef
        let field: FieldKey
        let purpose: Purpose
    }
    var syncError: UserFacingError?

    private(set) var lockAllCalls = 0
    private(set) var lockedAccountIds: [String] = []
    private(set) var syncedAccountIds: [String] = []
    private(set) var searchQueries: [String] = []
    private(set) var itemRequests: [ItemRef] = []
    private(set) var revealRequests: [RevealRequest] = []
    private(set) var timeoutMinutes: UInt32?
    private(set) var touchCalls = 0

    init(accounts: [AccountView] = []) {
        self.accountList = accounts
    }

    static func account(
        _ id: String, email: String, server: String = "bitwarden.com", unlocked: Bool
    ) -> AccountView {
        AccountView(id: id, email: email, serverLabel: server, unlocked: unlocked)
    }

    // MARK: VaultAPI

    func accounts() -> [AccountView] { accountList }

    /// When set, `search` returns its rows instead of `rows`.
    var searchHandler: ((String, UInt32) -> [ItemRow])?

    func search(query: String, limit: UInt32) -> [ItemRow] {
        searchQueries.append(query)
        if let searchHandler { return searchHandler(query, limit) }
        return Array(rows.prefix(Int(limit)))
    }

    func item(_ ref: ItemRef) throws(UserFacingError) -> ItemDetail {
        itemRequests.append(ref)
        guard let detail = details[ref] else { throw .unknownItem }
        return detail
    }

    func reveal(_ ref: ItemRef, field: FieldKey, purpose: Purpose) throws(UserFacingError) -> String {
        revealRequests.append(RevealRequest(item: ref, field: field, purpose: purpose))
        guard let value = fieldValues[ref]?[field] else { throw .unknownItem }
        return value
    }

    func totp(_ ref: ItemRef) throws(UserFacingError) -> TotpCode { throw .unknownItem }

    func recordUse(_ ref: ItemRef) throws(UserFacingError) {}

    func lock(accountId: String) throws(UserFacingError) {
        guard let index = accountList.firstIndex(where: { $0.id == accountId }) else {
            throw .unknownAccount
        }
        lockedAccountIds.append(accountId)
        accountList[index].unlocked = false
    }

    func lockAll() {
        lockAllCalls += 1
        for index in accountList.indices { accountList[index].unlocked = false }
    }

    func removeAccount(accountId: String) throws(UserFacingError) {
        accountList.removeAll { $0.id == accountId }
    }

    func unlockPassword(accountId: String, password: String) async throws(UserFacingError) {
        throw .invalidCredentials
    }

    func unlockUserKey(accountId: String, key: Data) throws(UserFacingError) {
        throw .invalidCredentials
    }

    func verifyPassword(accountId: String, password: String) async throws(UserFacingError) {
        throw .invalidCredentials
    }

    func verifyUserKey(accountId: String, key: Data) throws(UserFacingError) {
        throw .invalidCredentials
    }

    func exportUserKey(accountId: String) throws(UserFacingError) -> Data { throw .locked }

    func sync(accountId: String) async throws(UserFacingError) -> SyncReport {
        syncedAccountIds.append(accountId)
        if let syncError { throw syncError }
        return SyncReport(changed: false, items: 0, skipped: 0, failedOrgs: 0)
    }

    func makeLogin(server: ServerChoice) throws(UserFacingError) -> Login { throw .other }

    func makeResumeLogin(accountId: String) throws(UserFacingError) -> Login { throw .other }

    func resumeSession(accountId: String, login: Login) async throws(UserFacingError) {
        throw .other
    }

    func setTimeoutMinutes(_ minutes: UInt32) { timeoutMinutes = minutes }

    func tick() -> [TimedOut] { [] }

    func touch() { touchCalls += 1 }
}
