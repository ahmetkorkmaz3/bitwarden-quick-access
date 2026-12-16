use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

/// Core errors. No variant carries a secret: `Crypto`, `InvalidEncString`, `Sso`,
/// `Protocol` and `Storage` hold compile-time strings only, `Network` holds the transport error without its URL, and
/// `Server` holds the message the server sent (untrusted text, not request data).
#[derive(Debug, Error)]
pub enum Error {
    #[error("crypto error: {0}")]
    Crypto(&'static str),
    #[error("invalid EncString: {0}")]
    InvalidEncString(&'static str),
    #[error("MAC mismatch")]
    MacMismatch,
    #[error("unsupported EncString type {0}")]
    UnsupportedEncType(u8),
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("new device verification required")]
    NewDeviceVerificationRequired,
    #[error("two-factor authentication required")]
    TwoFactorRequired(crate::api::identity::TwoFactorChallenge),
    #[error("rate limited")]
    RateLimited,
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("SSO error: {0}")]
    Sso(&'static str),
    #[error("account has no master-password key (TDE / Key Connector not supported)")]
    NoMasterPasswordKey,
    /// The server answer is not in the expected shape.
    #[error("protocol error: {0}")]
    Protocol(&'static str),
    #[error("vault is locked")]
    Locked,
    /// The refresh token is invalid too: a new login is needed.
    #[error("session expired")]
    SessionExpired,
    /// The user key was rotated on the server: the key in memory no longer opens the
    /// account's keys. The vault stays open with the old data. The account must be
    /// removed and added again (a new login). A wrong password is `InvalidCredentials`.
    #[error("account key was rotated on the server")]
    KeyRotated,
    #[error("unknown account")]
    UnknownAccount,
    #[error("unknown item")]
    UnknownItem,
    #[error("account already exists")]
    AccountExists,
    /// The item asks for the master password again before use.
    #[error("master password re-prompt required")]
    RepromptRequired,
    /// An organization item with "hide password": it can be filled, never shown or copied.
    #[error("password is hidden by organization policy")]
    PasswordHidden,
    /// A server URL that is `http://` (not loopback) or carries user info.
    #[error("insecure server URL")]
    InsecureServerUrl,
    /// A disk read or write failed. Carries no path and no content.
    #[error("storage error: {0}")]
    Storage(&'static str),
}
