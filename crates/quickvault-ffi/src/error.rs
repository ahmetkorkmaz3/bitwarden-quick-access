//! The one error type the Swift side sees.

use quickvault_core::Error;

/// Errors of the vault and the login. No variant carries a secret: every message is fixed
/// text, except `Server` (the message the server sent: untrusted text, not request data)
/// and `Network` (the transport error, without its URL). `Other` holds the fixed text of
/// a core error.
///
/// `TwoFactorRequired` and `NewDeviceVerificationRequired` of the core never come out
/// here: the login turns them into a `LoginStep`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum VaultError {
    #[error("vault is locked")]
    Locked,
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("master password re-prompt required")]
    RepromptRequired,
    #[error("password is hidden by organization policy")]
    PasswordHidden,
    #[error("session expired")]
    SessionExpired,
    #[error("account key was rotated on the server")]
    KeyRotated,
    #[error("account already exists")]
    AccountExists,
    #[error("unknown account")]
    UnknownAccount,
    #[error("unknown item")]
    UnknownItem,
    #[error("rate limited")]
    RateLimited,
    #[error("insecure server URL")]
    InsecureServerUrl,
    #[error("account has no master-password key")]
    NoMasterPasswordKey,
    #[error("network error: {message}")]
    Network { message: String },
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    #[error("{message}")]
    Other { message: String },
}

impl VaultError {
    /// An `Other` with fixed text.
    pub(crate) fn other(message: &'static str) -> VaultError {
        VaultError::Other {
            message: message.to_string(),
        }
    }
}

impl From<Error> for VaultError {
    fn from(e: Error) -> VaultError {
        match e {
            Error::Locked => VaultError::Locked,
            Error::InvalidCredentials => VaultError::InvalidCredentials,
            Error::RepromptRequired => VaultError::RepromptRequired,
            Error::PasswordHidden => VaultError::PasswordHidden,
            Error::SessionExpired => VaultError::SessionExpired,
            Error::KeyRotated => VaultError::KeyRotated,
            Error::AccountExists => VaultError::AccountExists,
            Error::UnknownAccount => VaultError::UnknownAccount,
            Error::UnknownItem => VaultError::UnknownItem,
            Error::RateLimited => VaultError::RateLimited,
            Error::InsecureServerUrl => VaultError::InsecureServerUrl,
            Error::NoMasterPasswordKey => VaultError::NoMasterPasswordKey,
            Error::Network(message) => VaultError::Network { message },
            Error::Server { status, message } => VaultError::Server { status, message },
            // The login flow turns these into steps; one that gets here is a flow bug.
            Error::TwoFactorRequired(_) | Error::NewDeviceVerificationRequired => {
                VaultError::other("unexpected login step")
            }
            // Compile-time text only (see the core `Error`).
            e @ (Error::Crypto(_)
            | Error::InvalidEncString(_)
            | Error::MacMismatch
            | Error::UnsupportedEncType(_)
            | Error::Sso(_)
            | Error::Protocol(_)
            | Error::Storage(_)) => VaultError::Other {
                message: e.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quickvault_core::api::identity::TwoFactorChallenge;

    #[test]
    fn error_mapping_keeps_no_secret() {
        // Each core error, and the fixed text its `VaultError` must have.
        let fixed: Vec<(Error, &str)> = vec![
            (Error::Locked, "vault is locked"),
            (Error::InvalidCredentials, "invalid credentials"),
            (
                Error::RepromptRequired,
                "master password re-prompt required",
            ),
            (
                Error::PasswordHidden,
                "password is hidden by organization policy",
            ),
            (Error::SessionExpired, "session expired"),
            (Error::KeyRotated, "account key was rotated on the server"),
            (Error::AccountExists, "account already exists"),
            (Error::UnknownAccount, "unknown account"),
            (Error::UnknownItem, "unknown item"),
            (Error::RateLimited, "rate limited"),
            (Error::InsecureServerUrl, "insecure server URL"),
            (
                Error::NoMasterPasswordKey,
                "account has no master-password key",
            ),
            (
                Error::NewDeviceVerificationRequired,
                "unexpected login step",
            ),
            (
                Error::TwoFactorRequired(TwoFactorChallenge {
                    providers: vec![],
                    raw: serde_json::Value::Null,
                    sso_email_session_token: None,
                    email: Some("secret@example.test".into()),
                }),
                "unexpected login step",
            ),
            (Error::Crypto("bad key"), "crypto error: bad key"),
            (Error::InvalidEncString("x"), "invalid EncString: x"),
            (Error::MacMismatch, "MAC mismatch"),
            (Error::UnsupportedEncType(9), "unsupported EncString type 9"),
            (Error::Sso("state"), "SSO error: state"),
            (Error::Protocol("p"), "protocol error: p"),
            (Error::Storage("s"), "storage error: s"),
        ];
        for (core, text) in fixed {
            let e = VaultError::from(core);
            assert_eq!(e.to_string(), text);
            // Debug carries the same fixed text, nothing more.
            assert!(!format!("{e:?}").contains("secret"));
        }
        // The two variants that carry outside text: the server's message, and the
        // transport error (the core strips the URL).
        assert_eq!(
            VaultError::from(Error::Server {
                status: 400,
                message: "bad request".into()
            }),
            VaultError::Server {
                status: 400,
                message: "bad request".into()
            }
        );
        assert_eq!(
            VaultError::from(Error::Network("connection refused".into())).to_string(),
            "network error: connection refused"
        );
    }
}
