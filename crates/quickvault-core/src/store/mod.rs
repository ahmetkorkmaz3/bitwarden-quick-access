//! Encrypted per-account store on disk. The root directory comes from the caller.

mod account_store;
mod device;
mod files;

pub use account_store::{AccountHeader, AccountStore, SealedState};
pub use device::{load_or_create_device, load_or_create_device_at, DEVICE_FILE};
pub use files::write_atomic;
