//! One Bitwarden account: lock, unlock, sync and the policies that apply to it.

#[allow(clippy::module_inception)]
mod account;
pub mod login;
pub mod manager;
pub mod policy;
mod sync_job;
#[cfg(test)]
mod test_support;

pub use account::{Account, ItemCounts, SyncOutcome};
pub use login::{LoginDone, LoginFlow, LoginStep};
pub use manager::{AccountInfo, AccountManager, PageMatch, UnlockParams};
pub use policy::{max_vault_timeout, timeout_action, TimeoutAction};
pub use sync_job::{SyncDone, SyncJob};

/// Source of the current time. Injected so tests can move time (grant expiry, and the
/// lock timer of the account manager).
pub trait Clock: Send + Sync {
    /// Seconds since the Unix epoch.
    fn now_unix(&self) -> u64;
}

/// The system wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}
