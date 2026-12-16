//! The uniffi bridge between the QuickVault core and the macOS app.
//!
//! Swift sees two objects: [`Vault`] (all accounts: unlock, search, reveal, sync, the idle
//! lock) and [`Login`] (one login, step by step), plus the records and enums of
//! [`types`] and the one error type [`VaultError`]. Ids cross as UUID text; an id that is
//! not a UUID is `UnknownAccount` or `UnknownItem`.
//!
//! # The secret boundary
//!
//! - Into Rust: a password, a two-factor code, an API key secret, a pasted Duo or WebAuthn
//!   result and the user key bytes arrive as `String` / `Vec<u8>`. Each one is wrapped in
//!   `Zeroizing` as the first statement of the call, so the Rust copy is wiped when it is
//!   dropped. The Swift copy (and the buffer uniffi lifts it from) is outside Rust's
//!   control: the app keeps it as short as it can.
//! - Out of Rust: `Vault::reveal`, `Vault::totp` and `Vault::export_user_key` return a
//!   copy. The Rust value it was made from is wiped (`Zeroizing`); the copy handed to
//!   Swift is not, and the app owns it from there on.
//! - Errors carry no secret (see [`VaultError`]); `Debug` of the records shows no user
//!   text.
//!
//! # Locking
//!
//! `Vault` keeps the core `AccountManager` behind a `std::sync::Mutex` that is never held
//! across an `.await`: the KDF and the network part of a sync run without it, so `search`
//! answers while a sync or an unlock runs. Async calls run on uniffi's tokio runtime.

uniffi::setup_scaffolding!();

pub mod error;
pub mod login;
pub mod types;
pub mod vault;

pub use error::VaultError;
pub use login::Login;
pub use types::*;
pub use vault::Vault;
