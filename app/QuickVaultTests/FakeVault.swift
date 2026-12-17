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
    /// Items with master password reprompt: `reveal` and `totp` throw `repromptRequired`
    /// until `verifyPassword` grants the item's account.
    var repromptItems: Set<ItemRef> = []
    /// Fields the organization hides: `reveal` for copy or display throws `passwordHidden`.
    var hiddenFields: [ItemRef: Set<FieldKey>] = [:]
    /// The codes `totp` returns. A missing code throws `unknownItem`.
    var totpCodes: [ItemRef: TotpCode] = [:]
    /// The password `verifyPassword` accepts (`nil`: none).
    var masterPassword: String?
    private(set) var grantedAccounts: Set<String> = []
    private(set) var totpRequests: [ItemRef] = []
    private(set) var recordedUses: [ItemRef] = []
    private(set) var verifyPasswordCalls = 0

    private(set) var lockAllCalls = 0
    private(set) var lockedAccountIds: [String] = []
    private(set) var syncedAccountIds: [String] = []
    private(set) var searchQueries: [String] = []
    private(set) var itemRequests: [ItemRef] = []
    private(set) var revealRequests: [RevealRequest] = []
    private(set) var timeoutMinutes: UInt32?
    private(set) var touchCalls = 0

    /// Makes the user key that `exportUserKey` returns (Touch ID enrollment). It runs on each
    /// call, so the caller gets its own buffer. `nil`: `exportUserKey` throws `locked`.
    var exportUserKeyHandler: ((String) -> Data)?
    /// The user key bytes that `unlockUserKey` and `verifyUserKey` accept, per account.
    var acceptedUserKeys: [String: [UInt8]] = [:]
    /// The accounts of the `unlockUserKey` and `verifyUserKey` calls, in order.
    private(set) var unlockUserKeyCalls: [String] = []
    private(set) var verifyUserKeyCalls: [String] = []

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

    /// The cipher ids of the items that match the search context. `search` puts their rows
    /// first and sets `contextMatch`.
    var contextMatches: Set<String> = []
    /// The contexts `search` received, in order.
    private(set) var searchContexts: [SearchContext?] = []
    /// What `pageMatches` returns (for an unlocked account).
    var pageMatchResult: PageMatch = .noMatch
    private(set) var pageMatchRequests: [(item: ItemRef, pageURL: String)] = []

    func search(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow] {
        searchQueries.append(query)
        searchContexts.append(context)
        if let searchHandler { return searchHandler(query, limit) }
        let marked = rows.map { row -> ItemRow in
            var row = row
            row.contextMatch = contextMatches.contains(row.item.cipherId)
            return row
        }
        let ordered = marked.filter(\.contextMatch) + marked.filter { !$0.contextMatch }
        return Array(ordered.prefix(Int(limit)))
    }

    /// True: another call holds the vault (a sync applies), so `trySearch` returns `nil`.
    var busy = false

    func trySearch(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow]? {
        busy ? nil : search(query: query, context: context, limit: limit)
    }

    func pageMatches(_ ref: ItemRef, pageURL: String) throws(UserFacingError) -> PageMatch {
        pageMatchRequests.append((ref, pageURL))
        if let account = accountList.first(where: { $0.id == ref.accountId }), !account.unlocked {
            throw .locked
        }
        return pageMatchResult
    }

    func item(_ ref: ItemRef) throws(UserFacingError) -> ItemDetail {
        itemRequests.append(ref)
        guard let detail = details[ref] else { throw .unknownItem }
        return detail
    }

    func reveal(_ ref: ItemRef, field: FieldKey, purpose: Purpose) throws(UserFacingError) -> String {
        revealRequests.append(RevealRequest(item: ref, field: field, purpose: purpose))
        if repromptItems.contains(ref), !grantedAccounts.contains(ref.accountId) {
            throw .repromptRequired
        }
        if purpose != .fill, hiddenFields[ref]?.contains(field) == true { throw .passwordHidden }
        guard let value = fieldValues[ref]?[field] else { throw .unknownItem }
        return value
    }

    func totp(_ ref: ItemRef) throws(UserFacingError) -> TotpCode {
        totpRequests.append(ref)
        if repromptItems.contains(ref), !grantedAccounts.contains(ref.accountId) {
            throw .repromptRequired
        }
        guard let code = totpCodes[ref] else { throw .unknownItem }
        return code
    }

    func recordUse(_ ref: ItemRef) throws(UserFacingError) { recordedUses.append(ref) }

    /// The grant of a successful reprompt (master password or Touch ID).
    func grant(accountId: String) { grantedAccounts.insert(accountId) }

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

    private(set) var removedAccountIds: [String] = []

    func removeAccount(accountId: String) throws(UserFacingError) {
        removedAccountIds.append(accountId)
        accountList.removeAll { $0.id == accountId }
    }

    /// The password `unlockPassword` accepts per account; a wrong one throws
    /// `invalidCredentials`. `unlockPasswordError` wins when set.
    var unlockPasswords: [String: String] = [:]
    var unlockPasswordError: UserFacingError?
    private(set) var unlockPasswordCalls: [String] = []

    /// True: `unlockPassword` waits until `releaseUnlock()` (the KDF runs).
    var holdUnlock = false
    private var unlockWaiter: CheckedContinuation<Void, Never>?
    var isUnlockHeld: Bool { unlockWaiter != nil }

    func releaseUnlock() {
        unlockWaiter?.resume()
        unlockWaiter = nil
    }

    func unlockPassword(accountId: String, password: String) async throws(UserFacingError) {
        unlockPasswordCalls.append(accountId)
        if holdUnlock {
            await withCheckedContinuation { unlockWaiter = $0 }
        }
        if let unlockPasswordError { throw unlockPasswordError }
        guard let expected = unlockPasswords[accountId], expected == password else {
            throw .invalidCredentials
        }
        if let index = accountList.firstIndex(where: { $0.id == accountId }) {
            accountList[index].unlocked = true
        }
    }

    func unlockUserKey(accountId: String, key: Data) throws(UserFacingError) {
        unlockUserKeyCalls.append(accountId)
        guard let accepted = acceptedUserKeys[accountId], accepted == Array(key) else {
            throw .invalidCredentials
        }
        if let index = accountList.firstIndex(where: { $0.id == accountId }) {
            accountList[index].unlocked = true
        }
    }

    func verifyPassword(accountId: String, password: String) async throws(UserFacingError) {
        verifyPasswordCalls += 1
        guard let masterPassword, password == masterPassword else { throw .invalidCredentials }
        grantedAccounts.insert(accountId)
    }

    func verifyUserKey(accountId: String, key: Data) throws(UserFacingError) {
        verifyUserKeyCalls.append(accountId)
        guard let accepted = acceptedUserKeys[accountId], accepted == Array(key) else {
            throw .invalidCredentials
        }
        grantedAccounts.insert(accountId)
    }

    func exportUserKey(accountId: String) throws(UserFacingError) -> Data {
        guard let exportUserKeyHandler else { throw .locked }
        return exportUserKeyHandler(accountId)
    }

    /// Per-account sync errors (win over `syncError`).
    var syncErrors: [String: UserFacingError] = [:]
    /// The report a successful sync returns.
    var syncReport = SyncReport(changed: false, items: 0, skipped: 0, failedOrgs: 0)
    /// True: each sync waits until `releaseSyncs()`.
    var holdSyncs = false
    private var heldSyncs: [CheckedContinuation<Void, Never>] = []
    var heldSyncCount: Int { heldSyncs.count }

    func releaseSyncs() {
        let held = heldSyncs
        heldSyncs = []
        for continuation in held { continuation.resume() }
    }

    func sync(accountId: String) async throws(UserFacingError) -> SyncReport {
        syncedAccountIds.append(accountId)
        if holdSyncs {
            await withCheckedContinuation { heldSyncs.append($0) }
        }
        if let error = syncErrors[accountId] ?? syncError { throw error }
        return syncReport
    }

    /// The login `makeLogin` and `makeResumeLogin` return (`nil`: they throw
    /// `makeLoginError ?? .other`).
    var login: FakeLogin?
    var makeLoginError: UserFacingError?
    private(set) var madeLogins: [ServerChoice] = []
    private(set) var resumeLoginAccounts: [String] = []
    private(set) var resumedSessions: [String] = []
    var resumeSessionError: UserFacingError?

    func makeLogin(server: ServerChoice) throws(UserFacingError) -> any LoginAPI {
        madeLogins.append(server)
        if let makeLoginError { throw makeLoginError }
        guard let login else { throw .other }
        return login
    }

    func makeResumeLogin(accountId: String) throws(UserFacingError) -> any LoginAPI {
        resumeLoginAccounts.append(accountId)
        if let makeLoginError { throw makeLoginError }
        guard let login else { throw .other }
        return login
    }

    func resumeSession(accountId: String, login: any LoginAPI) async throws(UserFacingError) {
        resumedSessions.append(accountId)
        if let resumeSessionError { throw resumeSessionError }
    }

    func setTimeoutMinutes(_ minutes: UInt32) { timeoutMinutes = minutes }

    /// The policy limits `policyTimeoutMinutes` returns, per account (locked or not: the
    /// app decides which accounts count).
    var policyLimits: [String: UInt32] = [:]

    func policyTimeoutMinutes(accountId: String) -> UInt32? { policyLimits[accountId] }

    /// What `tick` returns; it also locks those accounts, as the core does.
    var timeouts: [TimedOut] = []
    private(set) var tickCalls = 0

    /// "tick" and "touch" in call order.
    private(set) var idleCalls: [String] = []

    func tick() -> [TimedOut] {
        tickCalls += 1
        idleCalls.append("tick")
        let result = timeouts
        timeouts = []
        for timedOut in result {
            if let index = accountList.firstIndex(where: { $0.id == timedOut.accountId }) {
                accountList[index].unlocked = false
            }
        }
        return result
    }

    func touch() {
        touchCalls += 1
        idleCalls.append("touch")
    }
}
