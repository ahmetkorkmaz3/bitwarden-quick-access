import Foundation
import QuickVaultCore

/// The real `VaultAPI`: wraps the Rust `Vault` of `QuickVaultCore`.
///
/// Synchronous Rust calls run on the main actor (they take a short lock, no network, no
/// KDF). Async Rust calls run on the core's tokio runtime; the main actor only awaits them.
/// Every `VaultError` becomes a `UserFacingError`. This type never logs or prints item data,
/// secrets or error text.
@MainActor
final class VaultService: VaultAPI {
    private let vault: Vault

    /// Opens (or creates) the store at `rootDirectory`. Every account starts locked.
    init(rootDirectory: URL) throws(UserFacingError) {
        do {
            try Self.prepareDirectory(rootDirectory)
        } catch {
            throw .other
        }
        vault = try Self.mapped { try Vault(rootDir: rootDirectory.path(percentEncoded: false)) }
    }

    /// `~/Library/Application Support/QuickVault/store`.
    nonisolated static func defaultStoreDirectory() -> URL {
        URL.applicationSupportDirectory
            .appending(path: "QuickVault", directoryHint: .isDirectory)
            .appending(path: "store", directoryHint: .isDirectory)
    }

    /// Creates the directory (and its missing parents) with mode 0700. An existing
    /// directory is left as it is: the Rust side checks and enforces the modes of the store.
    nonisolated static func prepareDirectory(_ url: URL) throws {
        try FileManager.default.createDirectory(
            at: url,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
    }

    // MARK: VaultAPI

    func accounts() -> [AccountView] { vault.accounts() }

    func search(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow] {
        vault.search(query: query, context: context, limit: limit)
    }

    func trySearch(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow]? {
        vault.trySearch(query: query, context: context, limit: limit)
    }

    func pageMatches(_ ref: ItemRef, pageURL: String) throws(UserFacingError) -> PageMatch {
        try Self.mapped { try vault.pageMatches(item: ref, pageUrl: pageURL) }
    }

    func item(_ ref: ItemRef) throws(UserFacingError) -> ItemDetail {
        try Self.mapped { try vault.item(item: ref) }
    }

    func reveal(_ ref: ItemRef, field: FieldKey, purpose: Purpose) throws(UserFacingError) -> String {
        try Self.mapped { try vault.reveal(item: ref, field: field, purpose: purpose) }
    }

    func totp(_ ref: ItemRef) throws(UserFacingError) -> TotpCode {
        try Self.mapped { try vault.totp(item: ref) }
    }

    func recordUse(_ ref: ItemRef) throws(UserFacingError) {
        try Self.mapped { try vault.recordUse(item: ref) }
    }

    func lock(accountId: String) throws(UserFacingError) {
        try Self.mapped { try vault.lock(accountId: accountId) }
    }

    func lockAll() { vault.lockAll() }

    func removeAccount(accountId: String) throws(UserFacingError) {
        try Self.mapped { try vault.removeAccount(accountId: accountId) }
    }

    func unlockPassword(accountId: String, password: String) async throws(UserFacingError) {
        try await Self.mappedAsync { try await vault.unlockPassword(accountId: accountId, password: password) }
    }

    func unlockUserKey(accountId: String, key: Data) throws(UserFacingError) {
        try Self.mapped { try vault.unlockUserKey(accountId: accountId, key: key) }
    }

    func verifyPassword(accountId: String, password: String) async throws(UserFacingError) {
        try await Self.mappedAsync { try await vault.verifyPassword(accountId: accountId, password: password) }
    }

    func verifyUserKey(accountId: String, key: Data) throws(UserFacingError) {
        try Self.mapped { try vault.verifyUserKey(accountId: accountId, key: key) }
    }

    func exportUserKey(accountId: String) throws(UserFacingError) -> Data {
        try Self.mapped { try vault.exportUserKey(accountId: accountId) }
    }

    func sync(accountId: String) async throws(UserFacingError) -> SyncReport {
        try await Self.mappedAsync { try await vault.sync(accountId: accountId) }
    }

    func makeLogin(server: ServerChoice) throws(UserFacingError) -> any LoginAPI {
        CoreLogin(try Self.mapped { try Login(vault: vault, server: server) })
    }

    func makeResumeLogin(accountId: String) throws(UserFacingError) -> any LoginAPI {
        CoreLogin(try Self.mapped { try Login.forAccount(vault: vault, accountId: accountId) })
    }

    func resumeSession(accountId: String, login: any LoginAPI) async throws(UserFacingError) {
        // Only a login this vault made can carry a session.
        guard let core = (login as? CoreLogin)?.login else { throw .other }
        try await Self.mappedAsync { try await vault.resumeSession(accountId: accountId, login: core) }
    }

    func setTimeoutMinutes(_ minutes: UInt32) { vault.setTimeoutMinutes(minutes: minutes) }

    func policyTimeoutMinutes(accountId: String) -> UInt32? { vault.policyTimeoutMinutes(accountId: accountId) }

    func tick() -> [TimedOut] { vault.tick() }

    func touch() { vault.touch() }

    // MARK: Error mapping

    private static func mapped<T>(_ body: () throws -> T) throws(UserFacingError) -> T {
        do {
            return try body()
        } catch {
            throw UserFacingError(any: error)
        }
    }

    private static func mappedAsync<T>(_ body: () async throws -> T) async throws(UserFacingError) -> T {
        do {
            return try await body()
        } catch {
            throw UserFacingError(any: error)
        }
    }
}
