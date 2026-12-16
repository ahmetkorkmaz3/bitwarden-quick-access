//! Encrypted per-account store on disk. The root directory comes from the caller.

mod account_store;
mod files;

pub use account_store::{AccountHeader, AccountStore, SealedState};
pub use files::write_atomic;
