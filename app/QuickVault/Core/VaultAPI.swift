import Foundation
import QuickVaultCore

/// The app's view of the Rust vault (`QuickVaultCore.Vault`): the same methods, with Swift
/// names. `VaultService` is the real one. The tests use a fake.
///
/// - Main actor: every call starts on the main actor. Synchronous calls run there and are
///   short (no network, no KDF). `search` stays synchronous: it runs on each keystroke and
///   has a 5 ms budget. The keystroke path uses `trySearch`, so a sync that holds the
///   vault never blocks typing. Async calls (KDF, network) run on the core's own runtime; the
///   caller awaits them, usually from a `Task`.
/// - Errors: every call throws `UserFacingError`, never the raw `VaultError`.
/// - Secrets: `reveal`, `totp` and `exportUserKey` return a copy that the caller owns.
///   Keep it only while it is used. Never log, print or store it.
@MainActor
protocol VaultAPI: AnyObject, Sendable {
    /// All accounts, locked or not.
    func accounts() -> [AccountView]

    /// Searches the unlocked accounts. Locked accounts give no rows. Items that match
    /// `context` (a page or an app) rank first and have `contextMatch` set.
    func search(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow]

    /// `search` that does not wait: `nil` when another call holds the vault (for example a
    /// sync that applies a large vault). The panel calls it on each keystroke.
    func trySearch(query: String, context: SearchContext?, limit: UInt32) -> [ItemRow]?

    /// Does the item belong to the web page? Throws `locked` when its account is locked.
    func pageMatches(_ ref: ItemRef, pageURL: String) throws(UserFacingError) -> PageMatch

    func item(_ ref: ItemRef) throws(UserFacingError) -> ItemDetail
    func reveal(_ ref: ItemRef, field: FieldKey, purpose: Purpose) throws(UserFacingError) -> String
    func totp(_ ref: ItemRef) throws(UserFacingError) -> TotpCode
    /// Counts one use of an item (ranks the search).
    func recordUse(_ ref: ItemRef) throws(UserFacingError)

    func lock(accountId: String) throws(UserFacingError)
    /// Locks every account (sleep, screen lock, user switch, "Lock All").
    func lockAll()
    /// Locks the account and deletes its files on this Mac.
    func removeAccount(accountId: String) throws(UserFacingError)

    func unlockPassword(accountId: String, password: String) async throws(UserFacingError)
    /// The Touch ID path.
    func unlockUserKey(accountId: String, key: Data) throws(UserFacingError)
    /// Master password reprompt: a grant for a few minutes.
    func verifyPassword(accountId: String, password: String) async throws(UserFacingError)
    func verifyUserKey(accountId: String, key: Data) throws(UserFacingError)
    /// The user key bytes, for the Touch ID wrap.
    func exportUserKey(accountId: String) throws(UserFacingError) -> Data

    func sync(accountId: String) async throws(UserFacingError) -> SyncReport

    /// A new login (add an account). A core `Login` needs the real `Vault`, so the vault
    /// makes it.
    func makeLogin(server: ServerChoice) throws(UserFacingError) -> any LoginAPI
    /// A login for `resumeSession` (after `sessionExpired`), bound to the account's server
    /// and device.
    func makeResumeLogin(accountId: String) throws(UserFacingError) -> any LoginAPI
    /// Gives the account the new session of `login` (after its `.done` step).
    func resumeSession(accountId: String, login: any LoginAPI) async throws(UserFacingError)

    /// The user's lock timeout. A policy may shorten it per account.
    func setTimeoutMinutes(_ minutes: UInt32)
    /// The shortest lock timeout, in minutes, that the account's organization policies
    /// allow. `nil` when the account is locked or no policy applies.
    func policyTimeoutMinutes(accountId: String) -> UInt32?
    /// Locks (or logs out) idle accounts. Call it about every 30 seconds.
    func tick() -> [TimedOut]
    /// User activity: restarts the idle timers.
    func touch()
}

/// The errors the app shows. Each one has a fixed message in `Localizable.xcstrings`.
/// No case carries server text, item data or a secret.
enum UserFacingError: Error, Equatable, Sendable {
    case locked
    case invalidCredentials
    case repromptRequired
    case passwordHidden
    case sessionExpired
    case keyRotated
    case accountExists
    case unknownAccount
    case unknownItem
    case rateLimited
    case insecureServerUrl
    case noMasterPasswordKey
    case network
    case server(status: UInt16)
    /// The app's own error, not the core's: an unlock lost two races with a lock of another
    /// account (the lock generation is shared, R19). The user tries again (M-2).
    case lockedDuringUnlock
    /// An unexpected error. A sync that ends with it locks the account (spec 9).
    case other

    init(_ error: VaultError) {
        switch error {
        case .Locked: self = .locked
        case .InvalidCredentials: self = .invalidCredentials
        case .RepromptRequired: self = .repromptRequired
        case .PasswordHidden: self = .passwordHidden
        case .SessionExpired: self = .sessionExpired
        case .KeyRotated: self = .keyRotated
        case .AccountExists: self = .accountExists
        case .UnknownAccount: self = .unknownAccount
        case .UnknownItem: self = .unknownItem
        case .RateLimited: self = .rateLimited
        case .InsecureServerUrl: self = .insecureServerUrl
        case .NoMasterPasswordKey: self = .noMasterPasswordKey
        // The server's message is untrusted text: it is dropped.
        case .Network: self = .network
        case .Server(let status, _): self = .server(status: status)
        case .Other: self = .other
        }
    }

    /// Maps any error of a core call. A uniffi internal error (for example a Rust panic)
    /// is `.other`.
    init(any error: any Error) {
        if let error = error as? UserFacingError {
            self = error
        } else if let error = error as? VaultError {
            self.init(error)
        } else {
            self = .other
        }
    }

    /// The localized message for the user.
    var message: String {
        switch self {
        case .locked:
            String(localized: "The vault is locked.")
        case .invalidCredentials:
            String(localized: "The password or code is not correct.")
        case .repromptRequired:
            String(localized: "Enter your master password to use this item.")
        case .passwordHidden:
            String(localized: "Hidden by your organization")
        case .sessionExpired:
            String(localized: "Your session has expired. Sign in again.")
        case .keyRotated:
            String(localized: "Your encryption key has changed. Remove the account and add it again.")
        case .accountExists:
            String(localized: "This account is already on this Mac.")
        case .unknownAccount:
            String(localized: "The account was not found.")
        case .unknownItem:
            String(localized: "The item was not found.")
        case .rateLimited:
            String(localized: "Too many attempts. Wait a moment and try again.")
        case .insecureServerUrl:
            String(localized: "The server address must start with https://.")
        case .noMasterPasswordKey:
            String(localized: "This account cannot be unlocked with a master password.")
        case .network:
            String(localized: "Could not connect to the server.")
        case .server(let status):
            String(localized: "The server returned an error (\(Int(status))).")
        case .lockedDuringUnlock:
            String(localized: "The vault locked during unlock. Try again.")
        case .other:
            String(localized: "An unexpected error occurred.")
        }
    }
}
