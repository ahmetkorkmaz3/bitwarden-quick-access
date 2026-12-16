use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

/// Core errors. No variant carries a secret: `Crypto`, `InvalidEncString` and `Sso` hold
/// compile-time strings only, `Network` holds the transport error without its URL, and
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
}
