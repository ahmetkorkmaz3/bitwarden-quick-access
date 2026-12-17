//! All accounts of the user: one search index over the unlocked ones, and the idle lock.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;
use zeroize::Zeroizing;

use super::login::LoginDone;
use super::sync_job::{SyncDone, SyncJob};
use super::{Account, Clock, ItemCounts, SyncOutcome, TimeoutAction};
use crate::api::environment::Region;
use crate::crypto::{Kdf, MasterKey, SymmetricKey};
use crate::device::DeviceIdentity;
use crate::store::AccountStore;
use crate::vault::decrypt::{FieldRef, ItemId, ItemSummary, RepromptGrant, RevealPurpose};
use crate::vault::model::UriMatchType;
use crate::vault::search::{Context, SearchHit, SearchIndex, UsageStats};
use crate::vault::uri_match::uri_matches;
use crate::{Error, Result};

/// The lock timeout when the user has not chosen one.
const DEFAULT_TIMEOUT_MINUTES: u32 = 15;

/// Whether an item belongs to a web page (see `AccountManager::page_matches`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMatch {
    /// A login URI of the item matches the page.
    Matches,
    /// The item has login URIs, none matches (or the page URL carries userinfo).
    NoMatch,
    /// The item has no login URI to compare.
    NoUris,
    /// The page text is not a URL.
    BadUrl,
}

/// What a UI shows about one account.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountInfo {
    pub id: Uuid,
    pub email: String,
    pub region: Region,
    pub unlocked: bool,
}

impl fmt::Debug for AccountInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountInfo")
            .field("id", &self.id)
            .field("email", &"<hidden>")
            .field("region", &self.region)
            .field("unlocked", &self.unlocked)
            .finish()
    }
}

/// The KDF input of one account: no secret. The caller derives the master key with it
/// (`derive_master_key_async`) without the manager's lock, then calls
/// `unlock_with_master_key`.
#[derive(Clone, PartialEq, Eq)]
pub struct UnlockParams {
    pub email: String,
    pub kdf: Kdf,
}

impl fmt::Debug for UnlockParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnlockParams")
            .field("email", &"<hidden>")
            .field("kdf", &self.kdf)
            .finish()
    }
}

/// Owns the accounts, the merged search index, the idle timers and the reprompt grants.
///
/// Every account starts locked. The caller unlocks one with `unlock_with_master_key` or
/// `unlock_with_user_key`; both put its items into the index. Long work runs without a
/// borrow of the manager: the KDF (with `unlock_params`) and the network part of a sync
/// (`sync_begin`, `SyncJob::run`, `sync_apply`).
pub struct AccountManager {
    store: AccountStore,
    clock: Arc<dyn Clock>,
    /// Sorted by email (case-insensitive), then id.
    accounts: Vec<Account>,
    index: SearchIndex,
    timeout_minutes: u32,
    /// Last activity (unix seconds) of each account that is unlocked.
    last_activity: HashMap<Uuid, u64>,
    /// The reprompt grant of each account, if any. A lock drops it.
    grants: HashMap<Uuid, RepromptGrant>,
    /// The usage counters of all unlocked accounts, merged (ranks the search hits).
    usage: UsageStats,
    /// The unlock epoch of each account: a new value on every unlock, so a sync job that
    /// began before a lock and an unlock is not applied.
    epochs: HashMap<Uuid, u64>,
    last_epoch: u64,
    /// The unlock epoch of each account at its last log out. A sync job of that epoch or
    /// an older one must not write its rotated refresh token back.
    logged_out: HashMap<Uuid, u64>,
    /// Accounts whose log out could not write the empty refresh token: the old one may
    /// still be on disk. Kept for the manager's life (until the write succeeds or the
    /// account is removed), so a LogOut never turns into a Lock: the next unlock writes
    /// the empty token first, and `sync_begin` is `SessionExpired` while the mark stays.
    pending_log_out: HashSet<Uuid>,
}

/// Lets accounts share the one boxed clock of the manager.
struct BoxedClock(Box<dyn Clock + Send + Sync>);

impl Clock for BoxedClock {
    fn now_unix(&self) -> u64 {
        self.0.now_unix()
    }
}

fn sort_key(a: &Account) -> (String, Uuid) {
    (a.header().email.to_lowercase(), a.id())
}

impl fmt::Debug for AccountManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountManager")
            .field("accounts", &self.accounts.len())
            .field("timeout_minutes", &self.timeout_minutes)
            .finish_non_exhaustive()
    }
}

impl AccountManager {
    /// Loads every account of the store, locked. A directory with a corrupt header is not
    /// listed by the store, so one bad account never blocks the others.
    pub fn load(
        store: AccountStore,
        clock: Box<dyn Clock + Send + Sync>,
    ) -> Result<AccountManager> {
        let clock: Arc<dyn Clock> = Arc::new(BoxedClock(clock));
        let mut accounts: Vec<Account> = store
            .list()?
            .into_iter()
            .map(|h| Account::locked(h).with_clock(clock.clone()))
            .collect();
        accounts.sort_by_key(sort_key);
        Ok(AccountManager {
            store,
            clock,
            accounts,
            index: SearchIndex::default(),
            timeout_minutes: DEFAULT_TIMEOUT_MINUTES,
            last_activity: HashMap::new(),
            grants: HashMap::new(),
            usage: UsageStats::new(),
            epochs: HashMap::new(),
            last_epoch: 0,
            logged_out: HashMap::new(),
            pending_log_out: HashSet::new(),
        })
    }

    pub fn accounts(&self) -> Vec<AccountInfo> {
        self.accounts
            .iter()
            .map(|a| AccountInfo {
                id: a.id(),
                email: a.header().email.clone(),
                region: a.header().region.clone(),
                unlocked: a.is_unlocked(),
            })
            .collect()
    }

    fn position(&self, id: Uuid) -> Result<usize> {
        self.accounts
            .iter()
            .position(|a| a.id() == id)
            .ok_or(Error::UnknownAccount)
    }

    fn account(&self, id: Uuid) -> Result<&Account> {
        Ok(&self.accounts[self.position(id)?])
    }

    /// The account of an item. An item of an account that is not listed is `UnknownItem`.
    fn account_of(&self, item: ItemId) -> Result<&Account> {
        self.account(item.account).map_err(|_| Error::UnknownItem)
    }

    /// Merges the usage counters of the unlocked accounts again.
    fn refresh_usage(&mut self) {
        let mut usage = UsageStats::new();
        for a in &self.accounts {
            if let Ok(u) = a.usage() {
                usage.merge(u);
            }
        }
        self.usage = usage;
    }

    /// After an unlock: a new epoch, a fresh idle timer, the items in the index.
    fn unlocked(&mut self, id: Uuid) -> Result<()> {
        self.last_epoch += 1;
        self.epochs.insert(id, self.last_epoch);
        self.last_activity.insert(id, self.clock.now_unix());
        let r = self.refresh_index(id);
        self.refresh_usage();
        r
    }

    /// The KDF input of an account, to derive the master key without the manager's lock.
    pub fn unlock_params(&self, id: Uuid) -> Result<UnlockParams> {
        let h = self.account(id)?.header();
        Ok(UnlockParams {
            email: h.email.clone(),
            kdf: h.kdf.clone(),
        })
    }

    /// Unlocks with a master key from `unlock_params` and indexes the items. A wrong key
    /// is `InvalidCredentials` and the account stays as it was. An account that is already
    /// unlocked only checks the key and restarts its idle timer: nothing is read again, so
    /// a refresh token that is not on disk yet is kept, and a running sync still applies.
    pub fn unlock_with_master_key(&mut self, id: Uuid, key: &MasterKey) -> Result<()> {
        let pos = self.position(id)?;
        let was_unlocked = self.accounts[pos].is_unlocked();
        self.accounts[pos].unlock_with_master_key(&self.store, key)?;
        self.after_unlock(id, was_unlocked)
    }

    /// Unlocks with the user key itself (the Touch ID path), with the same rules.
    pub fn unlock_with_user_key(&mut self, id: Uuid, key: SymmetricKey) -> Result<()> {
        let pos = self.position(id)?;
        let was_unlocked = self.accounts[pos].is_unlocked();
        self.accounts[pos].unlock_with_user_key(&self.store, key)?;
        self.after_unlock(id, was_unlocked)
    }

    fn after_unlock(&mut self, id: Uuid, was_unlocked: bool) -> Result<()> {
        // A log out that could not write: forget the session first, before anything else
        // can use it. The vault stays usable offline either way.
        self.retry_log_out(id);
        if was_unlocked && self.epochs.contains_key(&id) {
            self.last_activity.insert(id, self.clock.now_unix());
            return Ok(());
        }
        self.unlocked(id)
    }

    /// The user key bytes, for the Touch ID wrap. `Locked` when locked.
    pub fn export_user_key(&self, id: Uuid) -> Result<Zeroizing<Vec<u8>>> {
        self.account(id)?.export_user_key()
    }

    /// A copy of the summary of one item. `Locked` when its account is locked.
    pub fn item(&self, id: ItemId) -> Result<ItemSummary> {
        self.account_of(id)?
            .summaries()?
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or(Error::UnknownItem)
    }

    /// Does one of the login URIs of the item match the page? Same rule as the context
    /// match of `search`: the per-URI match type, `Domain` when it has none. `Locked` when the
    /// account is locked, `UnknownItem` for an id that is not in the index.
    pub fn page_matches(&self, id: ItemId, page_url: &str) -> Result<PageMatch> {
        let item = self.item(id)?;
        let Ok(page) = url::Url::parse(page_url.trim()) else {
            return Ok(PageMatch::BadUrl);
        };
        if item.uris.is_empty() {
            return Ok(PageMatch::NoUris);
        }
        let hit = item
            .uris
            .iter()
            .any(|u| uri_matches(&u.uri, u.match_type, UriMatchType::Domain, &page));
        Ok(if hit {
            PageMatch::Matches
        } else {
            PageMatch::NoMatch
        })
    }

    /// How the stored items of an account split up. `Locked` when locked.
    pub fn item_counts(&self, id: Uuid) -> Result<ItemCounts> {
        self.account(id)?.item_counts()
    }

    /// Decrypts one field of one item. A reprompt item needs a grant from
    /// `verify_master_key` or `verify_user_key` of its account first.
    pub fn reveal(
        &self,
        id: ItemId,
        field: FieldRef,
        purpose: RevealPurpose,
    ) -> Result<Zeroizing<String>> {
        self.account_of(id)?
            .reveal(id, field, purpose, self.grants.get(&id.account))
    }

    /// The current TOTP code of an item and the seconds it stays valid (manager's clock).
    pub fn totp(&self, id: ItemId) -> Result<(Zeroizing<String>, u64)> {
        self.account_of(id)?
            .totp(id, self.grants.get(&id.account), self.clock.now_unix())
    }

    /// Checks the master key again (for reprompt items). On success the account holds a
    /// grant until it expires or the account locks.
    pub fn verify_master_key(&mut self, account: Uuid, key: &MasterKey) -> Result<()> {
        let grant = self.account(account)?.verify_master_key(key)?;
        self.grants.insert(account, grant);
        Ok(())
    }

    /// Checks a user key (the Touch ID path), with the same rules as `verify_master_key`.
    pub fn verify_user_key(&mut self, account: Uuid, key: &SymmetricKey) -> Result<()> {
        let grant = self.account(account)?.verify_user_key(key)?;
        self.grants.insert(account, grant);
        Ok(())
    }

    /// Counts one use of an item (manager's clock) and writes it to the sealed state.
    pub fn record_use(&mut self, id: ItemId) -> Result<()> {
        let pos = self.position(id.account).map_err(|_| Error::UnknownItem)?;
        let now = self.clock.now_unix();
        self.accounts[pos].record_use(&self.store, id, now)?;
        self.usage.record(id, now);
        Ok(())
    }

    /// Starts a sync: copies what the network part needs. Run the job without the
    /// manager's lock, then give the result to `sync_apply`. `Locked` when locked.
    ///
    /// An account with a log out that is still pending (its write failed) is
    /// `SessionExpired`, without a request: a new login is needed.
    pub fn sync_begin(&mut self, id: Uuid) -> Result<SyncJob> {
        let pos = self.position(id)?;
        if self.pending_log_out.contains(&id) {
            self.retry_log_out(id);
            return Err(Error::SessionExpired);
        }
        let epoch = self.epochs.get(&id).copied().unwrap_or(0);
        self.accounts[pos].sync_job(&self.store, epoch)
    }

    /// Applies a finished sync job:
    /// 1. An account that is not listed (removed) is `UnknownAccount`; nothing is written.
    /// 2. A rotated refresh token is written in every other case, also when locked.
    /// 3. A locked account, or one that was locked and unlocked again while the job ran,
    ///    does not take the vault: `Locked`.
    /// 4. Otherwise the vault, the header and the summaries are applied and indexed.
    ///
    /// A job that began before a log out of the account (`TimeoutAction::LogOut`) writes
    /// nothing, not even its tokens, and is `SessionExpired`.
    pub fn sync_apply(&mut self, mut done: SyncDone) -> Result<SyncOutcome> {
        let id = done.account;
        let pos = self.position(id)?;
        if self.logged_out.get(&id).is_some_and(|e| done.epoch <= *e) {
            return Err(Error::SessionExpired);
        }
        self.accounts[pos].apply_sync_tokens(&self.store, &mut done)?;
        let epoch = self.epochs.get(&id).copied().unwrap_or(0);
        if !self.accounts[pos].is_unlocked() || epoch != done.epoch {
            return Err(Error::Locked);
        }
        let outcome = self.accounts[pos].apply_sync_vault(&self.store, done)?;
        self.refresh_index(id)?;
        Ok(outcome)
    }

    /// Adds a new account (for example the one `Account::create_from_login` returned).
    ///
    /// The same region and user id, or the same account id, as a listed account is
    /// `AccountExists`. Then nothing of the listed account is touched; only the files of the
    /// rejected new account (a different id) are deleted, so no orphan stays on disk.
    pub fn add(&mut self, account: Account) -> Result<Uuid> {
        let id = account.id();
        let dup = self.accounts.iter().any(|a| {
            a.id() == id
                || (a.header().region == account.header().region
                    && a.header().user_id == account.header().user_id)
        });
        if dup {
            if !self.accounts.iter().any(|a| a.id() == id) {
                // Best effort: the new account's own directory only.
                let _ = self.store.remove(id);
            }
            return Err(Error::AccountExists);
        }
        let account = account.with_clock(self.clock.clone());
        if let Ok(items) = account.summaries() {
            // Index first: nothing is half-added if this panics or later steps change.
            self.index.replace_account(id, items.iter().cloned());
            self.last_activity
                .entry(id)
                .or_insert(self.clock.now_unix());
            self.last_epoch += 1;
            self.epochs.insert(id, self.last_epoch);
        }
        self.accounts.push(account);
        self.accounts.sort_by_key(sort_key);
        self.refresh_usage();
        Ok(id)
    }

    /// Takes the session of a new login of the same user, for example after
    /// `SessionExpired` (`LoginFlow::into_done`; create the flow with the account's own
    /// device id). Runs `Account::resume_session` with the flow's master key, so the KDF
    /// does not run again: the token must be of this account's user (`InvalidCredentials`
    /// otherwise), and its key must open to the user key in memory (`KeyRotated` when it
    /// holds another one). The account must be unlocked (`Locked`). On success a pending
    /// log out of the account is over: the new refresh token replaced the old one on disk.
    ///
    /// The login must have used the account's own device id, client id and server (see
    /// `resume_target`): else it is
    /// `Protocol("login does not match the account")` and nothing is written. (The token
    /// belongs to the device that logged in; the account would send it with its own
    /// device id, to its own server.)
    pub fn resume_session_with(&mut self, account: Uuid, done: LoginDone) -> Result<()> {
        let pos = self.position(account)?;
        let LoginDone {
            email,
            kdf,
            master_key,
            token,
            device_id,
            client_id,
            region,
        } = done;
        let h = self.accounts[pos].header();
        if h.device_id != device_id || h.client_id != client_id || h.region != region {
            return Err(Error::Protocol("login does not match the account"));
        }
        self.accounts[pos].resume_session_with_master_key(
            &self.store,
            &email,
            kdf,
            &master_key,
            token,
        )?;
        self.pending_log_out.remove(&account);
        Ok(())
    }

    /// The server and the device identity a login for `resume_session_with` of this
    /// account must use: the ones of its header (not the device file, not user input).
    pub fn resume_target(&self, id: Uuid) -> Result<(Region, DeviceIdentity)> {
        let h = self.account(id)?.header();
        Ok((
            h.region.clone(),
            DeviceIdentity::with_id(h.device_id, h.client_id),
        ))
    }

    /// Locks the account, removes its items from the index, then deletes its files. If the
    /// delete fails the account stays listed (locked) so the caller can try again.
    pub fn remove(&mut self, id: Uuid) -> Result<()> {
        let pos = self.position(id)?;
        self.accounts[pos].lock();
        self.index.remove_account(id);
        self.last_activity.remove(&id);
        self.grants.remove(&id);
        self.refresh_usage();
        self.store.remove(id)?;
        self.accounts.remove(pos);
        self.epochs.remove(&id);
        self.logged_out.remove(&id);
        self.pending_log_out.remove(&id);
        Ok(())
    }

    /// Direct access for tests (for example a lock behind the manager's back).
    #[cfg(test)]
    pub(crate) fn account_mut(&mut self, id: Uuid) -> Result<&mut Account> {
        let pos = self.position(id)?;
        if !self.accounts[pos].is_unlocked() {
            // Locked outside the manager: a later unlock must start a fresh idle timer.
            self.last_activity.remove(&id);
        }
        Ok(&mut self.accounts[pos])
    }

    /// Puts the items of an unlocked account into the search index and starts its idle
    /// timer if it is not running. Call it after an unlock and after a sync; a sync does
    /// not restart the timer (only `touch` does). A locked account is `Locked` and
    /// has no items in the index afterwards.
    pub fn refresh_index(&mut self, id: Uuid) -> Result<()> {
        let pos = self.position(id)?;
        match self.accounts[pos].summaries() {
            // The index keeps its own copies (wiped when it drops them); no temporary Vec.
            Ok(s) => self.index.replace_account(id, s.iter().cloned()),
            Err(e) => {
                self.index.remove_account(id);
                self.last_activity.remove(&id);
                return Err(e);
            }
        }
        // A sync is not user activity: only start the timer if it is not running. A lock
        // removes the entry, so the first refresh after an unlock starts a fresh timer.
        self.last_activity
            .entry(id)
            .or_insert(self.clock.now_unix());
        Ok(())
    }

    /// Searches the unlocked accounts. The usage counters of all of them rank the hits; a
    /// counter belongs to one `ItemId`, which names its account, so it only ranks that item.
    pub fn search(&self, query: &str, ctx: Option<&Context>, limit: usize) -> Vec<SearchHit> {
        // An account locked behind the manager's back leaves stale items until the next
        // tick. They must not take places of the limit: then all hits are ranked first.
        let stale = self
            .accounts
            .iter()
            .any(|a| !a.is_unlocked() && self.last_activity.contains_key(&a.id()));
        let ranked = if stale { usize::MAX } else { limit };
        let mut hits = self
            .index
            .search(query, ctx, &self.usage, self.clock.now_unix(), ranked);
        hits.retain(|h| {
            self.accounts
                .iter()
                .any(|a| a.id() == h.id.account && a.is_unlocked())
        });
        hits.truncate(limit);
        hits
    }

    /// Locks one account. The sealed state is written first if it holds a refresh token
    /// that is not on disk (best effort). An unknown id does nothing.
    pub fn lock(&mut self, id: Uuid) {
        if let Ok(pos) = self.position(id) {
            self.lock_at(pos);
        }
    }

    fn lock_at(&mut self, pos: usize) {
        let id = self.accounts[pos].id();
        let _ = self.accounts[pos].flush(&self.store);
        self.accounts[pos].lock();
        self.index.remove_account(id);
        self.last_activity.remove(&id);
        self.grants.remove(&id);
        self.refresh_usage();
    }

    /// Locks every account (sleep, screen lock, user switch).
    pub fn lock_all(&mut self) {
        for pos in 0..self.accounts.len() {
            let _ = self.accounts[pos].flush(&self.store);
            self.accounts[pos].lock();
        }
        self.index = SearchIndex::default();
        self.last_activity.clear();
        self.grants.clear();
        self.usage = UsageStats::new();
    }

    /// The user's lock timeout in minutes (default 15). A policy may shorten it per account.
    pub fn set_timeout(&mut self, minutes: u32) {
        self.timeout_minutes = minutes;
    }

    /// The longest lock timeout the account's organization policies allow. `None` when the
    /// account is locked, unknown, or no policy applies.
    pub fn policy_max_timeout(&self, id: Uuid) -> Option<Duration> {
        self.account(id).ok().and_then(Account::policy_max_timeout)
    }

    /// User activity: restarts the idle timer of every unlocked account.
    pub fn touch(&mut self) {
        let now = self.clock.now_unix();
        for a in &self.accounts {
            if a.is_unlocked() {
                self.last_activity.insert(a.id(), now);
            }
        }
    }

    /// Handles the accounts that were idle longer than their effective timeout, which is
    /// the smaller of the user's setting and the account's policy maximum. The policy
    /// action decides what happens: `Lock` locks; `LogOut` also clears the refresh token on
    /// disk (`Account::log_out`; the account stays listed and unlocks offline, and the app
    /// asks for a new login when the next sync is `SessionExpired`). Without a policy the
    /// action is `Lock`. Returns the ids with their action. Locked accounts are skipped.
    pub fn tick(&mut self) -> Vec<(Uuid, TimeoutAction)> {
        let now = self.clock.now_unix();
        let setting = Duration::from_secs(u64::from(self.timeout_minutes) * 60);
        let mut expired = Vec::new();
        let mut stale = Vec::new();
        for a in &self.accounts {
            let id = a.id();
            if !a.is_unlocked() {
                // Locked outside the manager: drop what is left of it.
                if self.last_activity.contains_key(&id) {
                    stale.push(id);
                }
                continue;
            }
            let effective = a.policy_max_timeout().map_or(setting, |p| p.min(setting));
            let last = *self.last_activity.entry(id).or_insert(now);
            if now.saturating_sub(last) >= effective.as_secs() {
                let action = a.policy_timeout_action().unwrap_or(TimeoutAction::Lock);
                expired.push((id, action));
            }
        }
        for &id in &stale {
            self.index.remove_account(id);
            self.last_activity.remove(&id);
            self.grants.remove(&id);
        }
        if !stale.is_empty() {
            self.refresh_usage();
        }
        for &(id, action) in &expired {
            if action == TimeoutAction::LogOut {
                self.log_out(id);
            }
            self.lock(id);
        }
        expired
    }

    /// Clears the session of an unlocked account and locks it (`Account::log_out`). A
    /// failed write still locks, and the log out stays pending (`pending_log_out`). Jobs of
    /// the current epoch or older are not applied afterwards.
    fn log_out(&mut self, id: Uuid) {
        let Ok(pos) = self.position(id) else { return };
        let epoch = self.epochs.get(&id).copied().unwrap_or(0);
        self.logged_out.insert(id, epoch);
        if self.accounts[pos].log_out(&self.store).is_err() {
            self.pending_log_out.insert(id);
        }
    }

    /// Writes the empty refresh token of a pending log out, when the account is unlocked
    /// (the key is needed). The mark goes only when the write succeeds.
    fn retry_log_out(&mut self, id: Uuid) {
        if !self.pending_log_out.contains(&id) {
            return;
        }
        let Ok(pos) = self.position(id) else { return };
        if self.accounts[pos].clear_session(&self.store).is_ok() {
            self.pending_log_out.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::policy::{TimeoutAction, POLICY_MAXIMUM_VAULT_TIMEOUT};
    use crate::account::test_support::{lines, serve, token_json, REV, SYNC, TOKEN};
    use crate::account::SyncOutcome;
    use crate::crypto::{derive_master_key, EncString, Kdf, SymmetricKey};
    use crate::device::ClientId;
    use crate::store::{AccountHeader, SealedState};
    use crate::vault::decrypt::ItemId;
    use crate::vault::decrypt::{FieldRef, RevealPurpose};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicU64, Ordering};
    use tempfile::TempDir;
    use zeroize::Zeroizing;

    const PASSWORD: &str = "correct horse";

    struct FakeClock(AtomicU64);

    impl Clock for FakeClock {
        fn now_unix(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    /// Lets the test keep a handle on the clock the manager owns.
    struct SharedClock(Arc<FakeClock>);

    impl Clock for SharedClock {
        fn now_unix(&self) -> u64 {
            self.0.now_unix()
        }
    }

    struct Fixture {
        dir: TempDir,
        clock: Arc<FakeClock>,
    }

    impl Fixture {
        fn new() -> Fixture {
            Fixture {
                dir: tempfile::tempdir().unwrap(),
                clock: Arc::new(FakeClock(AtomicU64::new(1_000_000))),
            }
        }

        fn store(&self) -> AccountStore {
            AccountStore::open(self.dir.path().join("qv")).unwrap()
        }

        fn manager(&self) -> AccountManager {
            AccountManager::load(self.store(), Box::new(SharedClock(self.clock.clone()))).unwrap()
        }

        fn advance(&self, secs: u64) {
            self.clock.0.fetch_add(secs, Ordering::SeqCst);
        }
    }

    fn kdf() -> Kdf {
        Kdf::Pbkdf2 { iterations: 1000 }
    }

    /// An account written to the store, with its user key.
    struct Seed {
        header: AccountHeader,
        key: SymmetricKey,
    }

    fn enc(k: &SymmetricKey, s: &str) -> String {
        EncString::encrypt(s.as_bytes(), k).to_string()
    }

    /// The sync JSON of a seeded account. An item whose name starts with "Reprompt" asks
    /// for the master password again.
    fn vault_json(
        key: &SymmetricKey,
        protected: &EncString,
        email: &str,
        user: u128,
        items: &[(u128, &str)],
        policy: Option<(u64, &str)>,
    ) -> String {
        let ciphers: Vec<Value> = items
            .iter()
            .map(|(id, name)| {
                json!({
                    "id": Uuid::from_u128(*id), "type": 1, "name": enc(key, name),
                    "revisionDate": "2026-01-01T00:00:00Z",
                    "reprompt": u8::from(name.starts_with("Reprompt")),
                    "login": { "username": enc(key, "u"), "password": enc(key, "p"),
                               "totp": enc(key, "JBSWY3DPEHPK3PXP") },
                })
            })
            .collect();
        let policies: Vec<Value> = policy
            .map(|(m, action)| {
                json!({
                    "id": Uuid::new_v4(), "organizationId": Uuid::new_v4(),
                    "type": POLICY_MAXIMUM_VAULT_TIMEOUT, "enabled": true,
                    "data": { "minutes": m, "action": action },
                })
            })
            .into_iter()
            .collect();
        json!({
            "profile": { "id": Uuid::from_u128(user), "email": email,
                         "key": protected.to_string(), "organizations": [] },
            "ciphers": ciphers, "folders": [], "collections": [], "policies": policies,
        })
        .to_string()
    }

    fn seed(
        store: &AccountStore,
        email: &str,
        user: u128,
        region: Region,
        items: &[(u128, &str)],
        policy_minutes: Option<u64>,
    ) -> Seed {
        seed_with_action(
            store,
            email,
            user,
            region,
            items,
            policy_minutes.map(|m| (m, "lock")),
        )
    }

    fn seed_with_action(
        store: &AccountStore,
        email: &str,
        user: u128,
        region: Region,
        items: &[(u128, &str)],
        policy: Option<(u64, &str)>,
    ) -> Seed {
        let mk = derive_master_key(PASSWORD, email, &kdf()).unwrap();
        let key = SymmetricKey::generate();
        let protected = EncString::encrypt(&key.to_bytes(), &mk.stretch());
        let sync = vault_json(&key, &protected, email, user, items, policy);
        let header = AccountHeader {
            account_id: Uuid::new_v4(),
            user_id: Uuid::from_u128(user),
            region,
            email: email.to_string(),
            kdf: kdf(),
            protected_user_key: protected,
            client_id: ClientId::Cli,
            device_id: Uuid::new_v4(),
            legacy_sync_revision: None,
        };
        store.save_vault(header.account_id, &sync, &key).unwrap();
        let sealed = SealedState {
            refresh_token: Zeroizing::new("rt".to_string()),
            usage: UsageStats::new(),
            last_sync_revision: Some(1),
        };
        store.save_state(header.account_id, &sealed, &key).unwrap();
        store.save_header(&header).unwrap();
        Seed { header, key }
    }

    impl Seed {
        fn id(&self) -> Uuid {
            self.header.account_id
        }

        fn item(&self, cipher: u128) -> ItemId {
            ItemId {
                account: self.id(),
                cipher: Uuid::from_u128(cipher),
            }
        }

        /// A new sync body of this account with `items`.
        fn vault(&self, items: &[(u128, &str)]) -> String {
            vault_json(
                &self.key,
                &self.header.protected_user_key,
                &self.header.email,
                self.header.user_id.as_u128(),
                items,
                None,
            )
        }

        fn master_key(&self, password: &str) -> crate::crypto::MasterKey {
            derive_master_key(password, &self.header.email, &kdf()).unwrap()
        }
    }

    fn unlock(m: &mut AccountManager, _store: &AccountStore, s: &Seed) {
        m.unlock_with_user_key(s.id(), s.key.clone()).unwrap();
    }

    fn two_accounts(f: &Fixture) -> (AccountManager, Seed, Seed) {
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github")],
            None,
        );
        let b = seed(
            &store,
            "b@example.test",
            2,
            Region::Eu,
            &[(0xb1, "Github Work")],
            None,
        );
        (f.manager(), a, b)
    }

    fn dir_exists(f: &Fixture, id: Uuid) -> bool {
        f.dir
            .path()
            .join("qv/accounts")
            .join(id.hyphenated().to_string())
            .exists()
    }

    #[test]
    fn all_accounts_load_locked() {
        let f = Fixture::new();
        let (m, a, b) = two_accounts(&f);
        let list = m.accounts();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|i| !i.unlocked));
        // Stable order: by email.
        assert_eq!(list[0].id, a.header.account_id);
        assert_eq!(list[1].id, b.header.account_id);
        assert!(m.search("github", None, 10).is_empty());
    }

    #[test]
    fn corrupt_header_does_not_block_other_accounts() {
        let f = Fixture::new();
        let (_, a, b) = two_accounts(&f);
        let bad = f
            .dir
            .path()
            .join("qv/accounts")
            .join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("header.json"), b"{ not json").unwrap();
        let m = f.manager();
        let ids: Vec<_> = m.accounts().iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![a.header.account_id, b.header.account_id]);
    }

    #[test]
    fn account_info_debug_hides_email() {
        let f = Fixture::new();
        let (m, _, _) = two_accounts(&f);
        let s = format!("{:?}", m.accounts());
        assert!(!s.contains("example.test"));
    }

    #[test]
    fn duplicate_account_is_rejected() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        let before = std::fs::read(
            f.dir
                .path()
                .join("qv/accounts")
                .join(a.header.account_id.hyphenated().to_string())
                .join("state.bin"),
        )
        .unwrap();
        // Same region + user id, new account id and its own files.
        let dup = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github")],
            None,
        );
        let dup_id = dup.header.account_id;
        let err = m.add(Account::locked(dup.header)).unwrap_err();
        assert!(matches!(err, Error::AccountExists));
        assert_eq!(m.accounts().len(), 2);
        // The existing account is intact; the rejected one leaves no orphan.
        assert!(dir_exists(&f, a.header.account_id));
        assert!(!dir_exists(&f, dup_id));
        let after = std::fs::read(
            f.dir
                .path()
                .join("qv/accounts")
                .join(a.header.account_id.hyphenated().to_string())
                .join("state.bin"),
        )
        .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn adding_the_same_account_id_twice_keeps_its_files() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let err = m.add(Account::locked(a.header.clone())).unwrap_err();
        assert!(matches!(err, Error::AccountExists));
        assert!(dir_exists(&f, a.header.account_id));
    }

    #[test]
    fn same_email_on_other_region_is_separate_account() {
        let f = Fixture::new();
        let (mut m, _, _) = two_accounts(&f);
        let store = f.store();
        let other = seed(
            &store,
            "a@example.test",
            1,
            Region::Eu,
            &[(0xc1, "Github")],
            None,
        );
        let id = m.add(Account::locked(other.header)).unwrap();
        assert_eq!(m.accounts().len(), 3);
        assert!(m.accounts().iter().any(|i| i.id == id));
    }

    #[test]
    fn add_unlocked_account_indexes_it() {
        let f = Fixture::new();
        let (mut m, _, _) = two_accounts(&f);
        let store = f.store();
        let s = seed(
            &store,
            "c@example.test",
            3,
            Region::Us,
            &[(0xc1, "Gitlab")],
            None,
        );
        let mut acc = Account::locked(s.header.clone());
        acc.unlock_with_user_key(&store, s.key.clone()).unwrap();
        let id = m.add(acc).unwrap();
        let hits = m.search("gitlab", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, id);
    }

    #[test]
    fn search_merges_unlocked_accounts_only() {
        let f = Fixture::new();
        let (mut m, a, b) = two_accounts(&f);
        let store = f.store();
        assert!(m.search("github", None, 10).is_empty());
        unlock(&mut m, &store, &a);
        let hits = m.search("github", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, a.header.account_id);
        unlock(&mut m, &store, &b);
        assert_eq!(m.search("github", None, 10).len(), 2);
        // An account locked behind the manager's back is not searched.
        m.account_mut(b.header.account_id).unwrap().lock();
        let hits = m.search("github", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, a.header.account_id);
    }

    #[test]
    fn usage_of_one_account_does_not_rank_items_of_another() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Mail")],
            None,
        );
        let b = seed(
            &store,
            "b@example.test",
            2,
            Region::Eu,
            &[(0xa1, "Mail")],
            None,
        );
        let mut m = f.manager();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        // Same cipher id in both accounts; only the item of B is used.
        let item_b = ItemId {
            account: b.header.account_id,
            cipher: Uuid::from_u128(0xa1),
        };
        for _ in 0..10 {
            m.record_use(item_b).unwrap();
        }
        let hits = m.search("mail", None, 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, item_b);
        assert!(hits[0].score > hits[1].score);
        assert_eq!(hits[1].id.account, a.header.account_id);
    }

    #[test]
    fn tick_locks_after_timeout() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        f.advance(14 * 60 + 59);
        assert!(m.tick().is_empty());
        f.advance(1);
        assert_eq!(m.tick(), vec![(a.header.account_id, TimeoutAction::Lock)]);
        assert!(!m.accounts()[0].unlocked);
        assert!(m.search("github", None, 10).is_empty());
        // A locked account is not ticked again.
        f.advance(10_000);
        assert!(m.tick().is_empty());
    }

    #[test]
    fn refresh_index_after_sync_does_not_restart_idle_timer() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        f.advance(10 * 60);
        // A background sync refreshes the index; that is not user activity.
        m.refresh_index(a.header.account_id).unwrap();
        f.advance(6 * 60);
        assert_eq!(m.tick(), vec![(a.header.account_id, TimeoutAction::Lock)]);
    }

    #[test]
    fn unlock_after_out_of_band_lock_starts_a_fresh_timer() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        f.advance(14 * 60);
        // Locked behind the manager's back, then unlocked again before a tick.
        m.account_mut(a.header.account_id).unwrap().lock();
        unlock(&mut m, &store, &a);
        f.advance(2 * 60);
        assert!(m.tick().is_empty());
    }

    #[test]
    fn touch_resets_idle_timer() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        f.advance(10 * 60);
        m.touch();
        f.advance(10 * 60);
        assert!(m.tick().is_empty());
        f.advance(5 * 60);
        assert_eq!(m.tick().len(), 1);
    }

    #[test]
    fn set_timeout_changes_the_limit() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        m.set_timeout(1);
        f.advance(60);
        assert_eq!(m.tick().len(), 1);
    }

    #[test]
    fn policy_timeout_shorter_than_setting_wins_per_account() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "A")],
            Some(5),
        );
        let b = seed(
            &store,
            "b@example.test",
            2,
            Region::Us,
            &[(0xb1, "B")],
            Some(60),
        );
        let c = seed(
            &store,
            "c@example.test",
            3,
            Region::Us,
            &[(0xc1, "C")],
            None,
        );
        let mut m = f.manager();
        for s in [&a, &b, &c] {
            unlock(&mut m, &store, s);
        }
        f.advance(5 * 60);
        assert_eq!(m.tick(), vec![(a.header.account_id, TimeoutAction::Lock)]);
        // Policy of 60 minutes is longer than the setting of 15: the setting wins.
        f.advance(10 * 60);
        let mut got: Vec<Uuid> = m.tick().into_iter().map(|(id, _)| id).collect();
        got.sort();
        let mut want = vec![b.header.account_id, c.header.account_id];
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn policy_max_timeout_is_per_unlocked_account() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "A")],
            Some(5),
        );
        let c = seed(
            &store,
            "c@example.test",
            3,
            Region::Us,
            &[(0xc1, "C")],
            None,
        );
        let mut m = f.manager();
        let (a_id, c_id) = (a.header.account_id, c.header.account_id);
        assert_eq!(
            m.policy_max_timeout(a_id),
            None,
            "Locked: no policy is known"
        );
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &c);
        assert_eq!(
            m.policy_max_timeout(a_id),
            Some(Duration::from_secs(5 * 60))
        );
        assert_eq!(m.policy_max_timeout(c_id), None);
        assert_eq!(m.policy_max_timeout(Uuid::nil()), None);
    }

    #[test]
    fn tick_reports_logout_action() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed_with_action(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "A")],
            Some((5, "logOut")),
        );
        let b = seed(
            &store,
            "b@example.test",
            2,
            Region::Us,
            &[(0xb1, "B")],
            None,
        );
        let mut m = f.manager();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        f.advance(5 * 60);
        assert_eq!(m.tick(), vec![(a.id(), TimeoutAction::LogOut)]);
        // Locked, still listed, and the refresh token on disk is gone. The vault cache
        // stays: the account unlocks offline.
        let info = m.accounts();
        assert_eq!(info.len(), 2);
        assert!(!info.iter().find(|i| i.id == a.id()).unwrap().unlocked);
        assert_eq!(disk_token(&f, &a), "");
        assert_eq!(stored_revision(&f, &a), Some(1));
        assert_eq!(disk_token(&f, &b), "rt");
        unlock(&mut m, &store, &a);
        assert!(m.item(a.item(0xa1)).is_ok());
        // The user's own timeout with no policy locks.
        f.advance(10 * 60);
        let got = m.tick();
        assert!(got.contains(&(b.id(), TimeoutAction::Lock)), "{got:?}");
    }

    #[tokio::test]
    async fn log_out_write_failure_still_ends_session() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        let store = f.store();
        let a = seed_with_action(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github")],
            Some((5, "logOut")),
        );
        let mut m = f.manager();
        unlock(&mut m, &store, &a);
        let dir = f
            .dir
            .path()
            .join("qv/accounts")
            .join(a.id().hyphenated().to_string());
        let mode =
            |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
        // Writes into the account folder fail (no write bit): the log out cannot write.
        mode(0o500);
        f.advance(5 * 60);
        assert_eq!(m.tick(), vec![(a.id(), TimeoutAction::LogOut)]);
        assert!(!m.accounts()[0].unlocked);
        assert_eq!(disk_token(&f, &a), "rt");
        // Still failing: the unlock works (offline), and no sync starts.
        unlock(&mut m, &store, &a);
        assert!(m.accounts()[0].unlocked);
        assert!(matches!(m.sync_begin(a.id()), Err(Error::SessionExpired)));
        assert_eq!(disk_token(&f, &a), "rt");
        m.lock(a.id());
        mode(0o700);
        // Writable again: the next unlock writes the empty token first.
        unlock(&mut m, &store, &a);
        assert_eq!(disk_token(&f, &a), "");
        assert_eq!(m.search("github", None, 10).len(), 1);
        // The session is over: the job fails without a request.
        let (client, _base, handle) = serve(vec![]).await;
        let done = m.sync_begin(a.id()).unwrap().run(&client).await;
        assert!(matches!(m.sync_apply(done), Err(Error::SessionExpired)));
        assert!(handle.await.unwrap().is_empty());
        assert_eq!(disk_token(&f, &a), "");
    }

    /// A login result of the seeded account's user (or of `sub`), with its key.
    fn login_done(s: &Seed, sub: Uuid) -> LoginDone {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let claims = URL_SAFE_NO_PAD.encode(json!({ "sub": sub.to_string() }).to_string());
        LoginDone {
            email: s.header.email.clone(),
            kdf: kdf(),
            master_key: s.master_key(PASSWORD),
            device_id: s.header.device_id,
            client_id: s.header.client_id,
            region: s.header.region.clone(),
            token: crate::api::identity::TokenResponse {
                access_token: Zeroizing::new(format!("h.{claims}.s")),
                refresh_token: Zeroizing::new("rt-new".into()),
                expires_in: 3600,
                key: Some(s.header.protected_user_key.clone()),
                private_key: None,
                kdf: None,
                two_factor_remember_token: None,
            },
        }
    }

    #[tokio::test]
    async fn resume_session_with_ends_a_pending_log_out() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        let store = f.store();
        let a = seed_with_action(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github")],
            Some((5, "logOut")),
        );
        let mut m = f.manager();
        // Locked: refused.
        assert!(matches!(
            m.resume_session_with(a.id(), login_done(&a, a.header.user_id)),
            Err(Error::Locked)
        ));
        unlock(&mut m, &store, &a);
        let dir = f
            .dir
            .path()
            .join("qv/accounts")
            .join(a.id().hyphenated().to_string());
        let mode =
            |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o500);
        f.advance(5 * 60);
        assert_eq!(m.tick(), vec![(a.id(), TimeoutAction::LogOut)]);
        unlock(&mut m, &store, &a);
        assert!(matches!(m.sync_begin(a.id()), Err(Error::SessionExpired)));
        mode(0o700);
        // Another user's token is refused and the log out stays pending.
        assert!(matches!(
            m.resume_session_with(a.id(), login_done(&a, Uuid::from_u128(0x9999))),
            Err(Error::InvalidCredentials)
        ));
        assert!(m.pending_log_out.contains(&a.id()));
        assert!(matches!(
            m.resume_session_with(Uuid::new_v4(), login_done(&a, a.header.user_id)),
            Err(Error::UnknownAccount)
        ));
        // The user's own new login: the new refresh token is on disk, the mark is gone.
        m.resume_session_with(a.id(), login_done(&a, a.header.user_id))
            .unwrap();
        assert!(!m.pending_log_out.contains(&a.id()));
        assert_eq!(disk_token(&f, &a), "rt-new");
        assert!(m.sync_begin(a.id()).is_ok());
    }

    #[tokio::test]
    async fn resume_session_with_refuses_another_device_or_server() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github")],
            None,
        );
        let mut m = f.manager();
        unlock(&mut m, &store, &a);
        let mismatch = Error::Protocol("login does not match the account");
        let mut other_device = login_done(&a, a.header.user_id);
        other_device.device_id = Uuid::new_v4();
        let r = m.resume_session_with(a.id(), other_device);
        assert_eq!(r.unwrap_err().to_string(), mismatch.to_string());
        let mut other_server = login_done(&a, a.header.user_id);
        other_server.region = Region::Eu;
        let r = m.resume_session_with(a.id(), other_server);
        assert_eq!(r.unwrap_err().to_string(), mismatch.to_string());
        let mut other_client = login_done(&a, a.header.user_id);
        other_client.client_id = match a.header.client_id {
            ClientId::Cli => ClientId::Desktop,
            ClientId::Desktop => ClientId::Cli,
        };
        let r = m.resume_session_with(a.id(), other_client);
        assert_eq!(r.unwrap_err().to_string(), mismatch.to_string());
        // The login target of the account is its own server and device.
        let (region, device) = m.resume_target(a.id()).unwrap();
        assert_eq!(region, a.header.region);
        assert_eq!(device.id, a.header.device_id);
        assert_eq!(device.client_id, a.header.client_id);
        assert!(matches!(
            m.resume_target(Uuid::new_v4()),
            Err(Error::UnknownAccount)
        ));
        // Nothing was written: the old refresh token is still on disk.
        assert_ne!(disk_token(&f, &a), "rt-new");
        m.resume_session_with(a.id(), login_done(&a, a.header.user_id))
            .unwrap();
        assert_eq!(disk_token(&f, &a), "rt-new");
    }

    #[tokio::test]
    async fn sync_begun_before_logout_does_not_restore_the_token() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed_with_action(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github")],
            Some((5, "logOut")),
        );
        let mut m = f.manager();
        unlock(&mut m, &store, &a);
        let (client, _base, handle) = serve(rotating_server_responses(&a)).await;
        let job = m.sync_begin(a.id()).unwrap();
        let done = job.run(&client).await;
        handle.await.unwrap();
        f.advance(5 * 60);
        assert_eq!(m.tick(), vec![(a.id(), TimeoutAction::LogOut)]);
        assert!(matches!(m.sync_apply(done), Err(Error::SessionExpired)));
        assert_eq!(disk_token(&f, &a), "");
    }

    #[test]
    fn unlock_of_unlocked_account_keeps_the_epoch() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        unlock(&mut m, &f.store(), &a);
        let epoch = m.epochs[&a.id()];
        // A wrong key is refused; the account stays unlocked.
        assert!(matches!(
            m.unlock_with_user_key(a.id(), SymmetricKey::generate()),
            Err(Error::InvalidCredentials)
        ));
        assert!(m.accounts()[0].unlocked);
        m.unlock_with_master_key(a.id(), &a.master_key(PASSWORD))
            .unwrap();
        // No new epoch: a sync job that runs now still applies.
        assert_eq!(m.epochs[&a.id()], epoch);
    }

    #[test]
    fn lock_all_clears_index() {
        let f = Fixture::new();
        let (mut m, a, b) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        assert_eq!(m.index.len(), 2);
        m.lock_all();
        assert!(m.index.is_empty());
        assert!(m.accounts().iter().all(|i| !i.unlocked));
        assert!(m.search("github", None, 10).is_empty());
    }

    #[test]
    fn lock_one_keeps_the_others() {
        let f = Fixture::new();
        let (mut m, a, b) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        m.lock(a.header.account_id);
        m.lock(Uuid::new_v4());
        let hits = m.search("github", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, b.header.account_id);
    }

    #[test]
    fn refresh_index_of_locked_account_is_locked_error() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        assert!(matches!(
            m.refresh_index(a.header.account_id),
            Err(Error::Locked)
        ));
        assert!(matches!(
            m.refresh_index(Uuid::new_v4()),
            Err(Error::UnknownAccount)
        ));
    }

    #[test]
    fn remove_deletes_from_disk_and_index() {
        let f = Fixture::new();
        let (mut m, a, b) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        m.remove(a.header.account_id).unwrap();
        assert!(!dir_exists(&f, a.header.account_id));
        assert!(dir_exists(&f, b.header.account_id));
        assert_eq!(m.accounts().len(), 1);
        let hits = m.search("github", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, b.header.account_id);
        assert!(matches!(
            m.remove(a.header.account_id),
            Err(Error::UnknownAccount)
        ));
        assert!(matches!(
            m.account_mut(a.header.account_id),
            Err(Error::UnknownAccount)
        ));
    }

    // ---- manager-level API ----

    const REPROMPT: u128 = 0xa2;

    /// Account A has a plain and a reprompt item, B has a reprompt item.
    fn reprompt_accounts(f: &Fixture) -> (AccountManager, Seed, Seed) {
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github"), (REPROMPT, "Reprompt bank")],
            None,
        );
        let b = seed(
            &store,
            "b@example.test",
            2,
            Region::Eu,
            &[(REPROMPT, "Reprompt mail")],
            None,
        );
        (f.manager(), a, b)
    }

    fn copy_password(m: &AccountManager, id: ItemId) -> Result<Zeroizing<String>> {
        m.reveal(id, FieldRef::Password, RevealPurpose::Copy)
    }

    #[test]
    fn unlock_with_master_key_indexes_items() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let params = m.unlock_params(a.id()).unwrap();
        assert_eq!(params.email, "a@example.test");
        assert_eq!(params.kdf, kdf());
        assert!(!format!("{params:?}").contains("example.test"));
        let mk = derive_master_key(PASSWORD, &params.email, &params.kdf).unwrap();
        m.unlock_with_master_key(a.id(), &mk).unwrap();
        assert!(m.accounts()[0].unlocked);
        let hits = m.search("github", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, a.id());
        assert!(matches!(
            m.unlock_params(Uuid::new_v4()),
            Err(Error::UnknownAccount)
        ));
    }

    #[test]
    fn wrong_master_key_is_invalid_credentials() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let e = m
            .unlock_with_master_key(a.id(), &a.master_key("wrong"))
            .unwrap_err();
        assert!(matches!(e, Error::InvalidCredentials), "{e:?}");
        let e = m
            .unlock_with_user_key(a.id(), SymmetricKey::generate())
            .unwrap_err();
        assert!(matches!(e, Error::InvalidCredentials), "{e:?}");
        assert!(!m.accounts()[0].unlocked);
        assert!(m.search("github", None, 10).is_empty());
        assert!(matches!(m.export_user_key(a.id()), Err(Error::Locked)));
        // The Touch ID path: the exported key unlocks.
        unlock(&mut m, &f.store(), &a);
        let exported = m.export_user_key(a.id()).unwrap();
        assert_eq!(&exported[..], &a.key.to_bytes()[..]);
    }

    #[test]
    fn reveal_reprompt_item_needs_verify() {
        let f = Fixture::new();
        let (mut m, a, _) = reprompt_accounts(&f);
        unlock(&mut m, &f.store(), &a);
        assert_eq!(&*copy_password(&m, a.item(0xa1)).unwrap(), "p");
        let rp = a.item(REPROMPT);
        assert!(matches!(
            copy_password(&m, rp),
            Err(Error::RepromptRequired)
        ));
        assert!(matches!(m.totp(rp), Err(Error::RepromptRequired)));
        assert!(matches!(
            m.verify_master_key(a.id(), &a.master_key("wrong")),
            Err(Error::InvalidCredentials)
        ));
        assert!(matches!(
            m.verify_user_key(a.id(), &SymmetricKey::generate()),
            Err(Error::InvalidCredentials)
        ));
        assert!(copy_password(&m, rp).is_err());
        m.verify_master_key(a.id(), &a.master_key(PASSWORD))
            .unwrap();
        assert_eq!(&*copy_password(&m, rp).unwrap(), "p");
        let (code, left) = m.totp(rp).unwrap();
        assert_eq!(code.len(), 6);
        assert!((1..=30).contains(&left));
        // The grant expires after five minutes on the manager's clock.
        f.advance(5 * 60);
        assert!(matches!(
            copy_password(&m, rp),
            Err(Error::RepromptRequired)
        ));
        // The Touch ID path stores a grant too.
        m.verify_user_key(a.id(), &a.key).unwrap();
        assert!(copy_password(&m, rp).is_ok());
    }

    #[test]
    fn grant_is_dropped_on_lock() {
        let f = Fixture::new();
        let (mut m, a, _) = reprompt_accounts(&f);
        let store = f.store();
        let rp = a.item(REPROMPT);
        for how in ["lock", "lock_all", "tick"] {
            unlock(&mut m, &store, &a);
            m.verify_user_key(a.id(), &a.key).unwrap();
            assert!(copy_password(&m, rp).is_ok(), "{how}");
            match how {
                "lock" => m.lock(a.id()),
                "lock_all" => m.lock_all(),
                _ => {
                    // The grant lasts 5 minutes: a 1-minute timeout locks first.
                    m.set_timeout(1);
                    f.advance(60);
                    assert_eq!(m.tick(), vec![(a.id(), TimeoutAction::Lock)]);
                    m.set_timeout(15);
                }
            }
            unlock(&mut m, &store, &a);
            assert!(
                matches!(copy_password(&m, rp), Err(Error::RepromptRequired)),
                "{how}"
            );
            m.lock(a.id());
        }
    }

    #[test]
    fn grant_of_other_account_does_not_count() {
        let f = Fixture::new();
        let (mut m, a, b) = reprompt_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        m.verify_master_key(a.id(), &a.master_key(PASSWORD))
            .unwrap();
        assert!(copy_password(&m, a.item(REPROMPT)).is_ok());
        assert!(matches!(
            copy_password(&m, b.item(REPROMPT)),
            Err(Error::RepromptRequired)
        ));
        // The key of A does not verify B.
        assert!(matches!(
            m.verify_user_key(b.id(), &a.key),
            Err(Error::InvalidCredentials)
        ));
        assert!(matches!(
            copy_password(&m, b.item(REPROMPT)),
            Err(Error::RepromptRequired)
        ));
    }

    /// (cipher id, name, login URIs as (uri, numeric match type)).
    type UriItem<'a> = (u128, &'a str, &'a [(&'a str, Option<u8>)]);

    /// Replaces the ciphers of a seeded account with `items` that carry login URIs
    /// (`match` is the numeric Bitwarden match type).
    fn seed_uris(store: &AccountStore, s: &Seed, items: &[UriItem]) {
        let plain: Vec<(u128, &str)> = items.iter().map(|(i, n, _)| (*i, *n)).collect();
        let mut v: Value = serde_json::from_str(&s.vault(&plain)).unwrap();
        for (c, (_, _, uris)) in v["ciphers"].as_array_mut().unwrap().iter_mut().zip(items) {
            c["login"]["uris"] = uris
                .iter()
                .map(|(u, m)| json!({ "uri": enc(&s.key, u), "match": m }))
                .collect();
        }
        store.save_vault(s.id(), &v.to_string(), &s.key).unwrap();
    }

    fn page_fixture(f: &Fixture) -> (AccountManager, Seed) {
        let store = f.store();
        let a = seed(&store, "a@example.test", 1, Region::Us, &[(1, "x")], None);
        seed_uris(
            &store,
            &a,
            &[
                (1, "Domain", &[("https://accounts.example.com/login", None)]),
                (2, "Never", &[("https://example.com", Some(5))]),
                (3, "None", &[]),
            ],
        );
        (f.manager(), a)
    }

    #[test]
    fn page_matches_domain() {
        let f = Fixture::new();
        let (mut m, a) = page_fixture(&f);
        unlock(&mut m, &f.store(), &a);
        assert_eq!(
            m.page_matches(a.item(1), "https://www.example.com/x")
                .unwrap(),
            PageMatch::Matches
        );
        assert_eq!(
            m.page_matches(a.item(1), "https://example.org").unwrap(),
            PageMatch::NoMatch
        );
    }

    #[test]
    fn page_matches_never_and_no_uris() {
        let f = Fixture::new();
        let (mut m, a) = page_fixture(&f);
        unlock(&mut m, &f.store(), &a);
        let page = "https://example.com/";
        assert_eq!(m.page_matches(a.item(2), page).unwrap(), PageMatch::NoMatch);
        assert_eq!(m.page_matches(a.item(3), page).unwrap(), PageMatch::NoUris);
        assert_eq!(
            m.page_matches(a.item(1), "not a url").unwrap(),
            PageMatch::BadUrl
        );
        assert_eq!(
            m.page_matches(a.item(1), "https://u:p@example.com")
                .unwrap(),
            PageMatch::NoMatch
        );
    }

    #[test]
    fn page_matches_locked_account() {
        let f = Fixture::new();
        let (m, a) = page_fixture(&f);
        assert!(matches!(
            m.page_matches(a.item(1), "https://example.com"),
            Err(Error::Locked)
        ));
    }

    #[test]
    fn item_of_locked_account_is_locked() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let id = a.item(0xa1);
        assert!(matches!(m.item(id), Err(Error::Locked)));
        assert!(matches!(copy_password(&m, id), Err(Error::Locked)));
        assert!(matches!(m.totp(id), Err(Error::Locked)));
        assert!(matches!(m.record_use(id), Err(Error::Locked)));
        assert!(matches!(m.item_counts(a.id()), Err(Error::Locked)));
        assert!(matches!(
            m.verify_user_key(a.id(), &a.key),
            Err(Error::Locked)
        ));
        unlock(&mut m, &f.store(), &a);
        let item = m.item(id).unwrap();
        assert_eq!(item.name, "Github");
        assert_eq!(item.id, id);
        assert_eq!(m.item_counts(a.id()).unwrap().usable, 1);
        assert!(matches!(m.item(a.item(0xdead)), Err(Error::UnknownItem)));
        let other = ItemId {
            account: Uuid::new_v4(),
            cipher: Uuid::from_u128(0xa1),
        };
        assert!(matches!(m.item(other), Err(Error::UnknownItem)));
        assert!(matches!(copy_password(&m, other), Err(Error::UnknownItem)));
    }

    #[test]
    fn search_limit_counts_only_unlocked_hits() {
        let f = Fixture::new();
        let store = f.store();
        let a = seed(
            &store,
            "a@example.test",
            1,
            Region::Us,
            &[(0xa1, "Github personal")],
            None,
        );
        let items: Vec<(u128, &str)> = (0..5).map(|i| (0xb0 + i, "Github")).collect();
        let b = seed(&store, "b@example.test", 2, Region::Eu, &items, None);
        let mut m = f.manager();
        unlock(&mut m, &store, &a);
        unlock(&mut m, &store, &b);
        for (c, _) in &items {
            m.record_use(b.item(*c)).unwrap();
        }
        // B is locked behind the manager's back: its items stay in the index until a tick.
        m.account_mut(b.id()).unwrap().lock();
        let hits = m.search("github", None, 1);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.account, a.id());
    }

    #[test]
    fn record_use_uses_manager_clock() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        f.advance(1234);
        let id = a.item(0xa1);
        m.record_use(id).unwrap();
        let now = f.clock.now_unix();
        assert_eq!(m.usage.get(id).unwrap().last_used_unix, now);
        // It is sealed: after a lock and an unlock the counter is still there.
        m.lock(a.id());
        assert!(
            m.usage.get(id).is_none(),
            "the cache drops a locked account"
        );
        unlock(&mut m, &store, &a);
        let u = m.usage.get(id).unwrap();
        assert_eq!((u.count, u.last_used_unix), (1, now));
        let u = m
            .account_mut(a.id())
            .unwrap()
            .usage()
            .unwrap()
            .get(id)
            .unwrap();
        assert_eq!(u.last_used_unix, now);
        assert!(matches!(
            m.record_use(a.item(0xdead)),
            Err(Error::UnknownItem)
        ));
    }

    // ---- split sync ----

    fn assert_send_static<T: Send + 'static>(_: &T) {}

    fn disk_token(f: &Fixture, s: &Seed) -> String {
        f.store()
            .load_state(s.id(), &s.key)
            .unwrap()
            .refresh_token
            .to_string()
    }

    fn stored_revision(f: &Fixture, s: &Seed) -> Option<i64> {
        f.store()
            .load_state(s.id(), &s.key)
            .unwrap()
            .last_sync_revision
    }

    fn vault_file(f: &Fixture, s: &Seed) -> Vec<u8> {
        std::fs::read(
            f.dir
                .path()
                .join("qv/accounts")
                .join(s.id().hyphenated().to_string())
                .join("vault.bin"),
        )
        .unwrap()
    }

    /// The server rotates the refresh token and has a new item ("Gitlab").
    fn rotating_server_responses(a: &Seed) -> Vec<(&'static str, String)> {
        vec![
            ("200 OK", token_json("at-2", "rt-2")),
            ("200 OK", "2".into()),
            ("200 OK", a.vault(&[(0xa1, "Github"), (0xa9, "Gitlab")])),
        ]
    }

    #[tokio::test]
    async fn sync_job_runs_without_manager_borrow() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        unlock(&mut m, &f.store(), &a);
        let (client, _base, handle) = serve(rotating_server_responses(&a)).await;
        let job = m.sync_begin(a.id()).unwrap();
        assert!(!format!("{job:?}").contains("rt"));
        let fut = async move { job.run(&client).await };
        assert_send_static(&fut);
        let task = tokio::spawn(fut);
        // The manager stays usable while the job runs.
        m.touch();
        assert_eq!(m.search("github", None, 10).len(), 1);
        let done = task.await.unwrap();
        let out = m.sync_apply(done).unwrap();
        assert!(out.changed);
        assert_eq!(lines(&handle.await.unwrap()), [TOKEN, REV, SYNC]);
        assert!(matches!(
            m.sync_begin(Uuid::new_v4()),
            Err(Error::UnknownAccount)
        ));
        m.lock(a.id());
        assert!(matches!(m.sync_begin(a.id()), Err(Error::Locked)));
    }

    #[tokio::test]
    async fn sync_apply_updates_index() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        unlock(&mut m, &f.store(), &a);
        assert!(m.search("gitlab", None, 10).is_empty());
        let (client, _base, handle) = serve(rotating_server_responses(&a)).await;
        let job = m.sync_begin(a.id()).unwrap();
        let done = job.run(&client).await;
        let out = m.sync_apply(done).unwrap();
        handle.await.unwrap();
        assert_eq!(
            out,
            SyncOutcome {
                changed: true,
                items: 2,
                skipped: 0,
                failed_orgs: 0
            }
        );
        let hits = m.search("gitlab", None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, a.item(0xa9));
        assert_eq!(disk_token(&f, &a), "rt-2");
        assert_eq!(stored_revision(&f, &a), Some(2));
        // Unchanged revision: nothing more is fetched, the new access token is used.
        let (client, _base, handle) = serve(vec![("200 OK", "2".into())]).await;
        let done = m.sync_begin(a.id()).unwrap().run(&client).await;
        assert!(!m.sync_apply(done).unwrap().changed);
        let seen = handle.await.unwrap();
        assert_eq!(seen, [(REV.to_string(), "Bearer at-2".to_string())]);
    }

    #[tokio::test]
    async fn sync_apply_after_lock_keeps_rotated_token() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        let before = vault_file(&f, &a);
        let (client, _base, handle) = serve(rotating_server_responses(&a)).await;
        let job = m.sync_begin(a.id()).unwrap();
        let done = job.run(&client).await;
        handle.await.unwrap();
        m.lock(a.id());
        assert!(matches!(m.sync_apply(done), Err(Error::Locked)));
        assert!(!m.accounts()[0].unlocked);
        assert_eq!(disk_token(&f, &a), "rt-2");
        assert_eq!(vault_file(&f, &a), before);
        assert_eq!(stored_revision(&f, &a), Some(1));
        unlock(&mut m, &store, &a);
        assert!(m.search("gitlab", None, 10).is_empty());
    }

    #[tokio::test]
    async fn sync_apply_after_remove_is_unknown_account() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        unlock(&mut m, &f.store(), &a);
        let (client, _base, handle) = serve(rotating_server_responses(&a)).await;
        let job = m.sync_begin(a.id()).unwrap();
        let done = job.run(&client).await;
        handle.await.unwrap();
        m.remove(a.id()).unwrap();
        assert!(matches!(m.sync_apply(done), Err(Error::UnknownAccount)));
        assert!(!dir_exists(&f, a.id()));
        assert_eq!(m.accounts().len(), 1);
    }

    #[tokio::test]
    async fn sync_apply_after_relock_and_unlock_drops_stale_vault() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let store = f.store();
        unlock(&mut m, &store, &a);
        let before = vault_file(&f, &a);
        let (client, _base, handle) = serve(rotating_server_responses(&a)).await;
        let job = m.sync_begin(a.id()).unwrap();
        let done = job.run(&client).await;
        handle.await.unwrap();
        m.lock(a.id());
        unlock(&mut m, &store, &a);
        assert!(matches!(m.sync_apply(done), Err(Error::Locked)));
        // The token is kept, the vault of the old unlock is not applied.
        assert!(m.accounts()[0].unlocked);
        assert_eq!(disk_token(&f, &a), "rt-2");
        assert_eq!(vault_file(&f, &a), before);
        assert!(m.search("gitlab", None, 10).is_empty());
        assert_eq!(m.search("github", None, 10).len(), 1);
        // The next sync uses the new access token and applies.
        let (client, _base, handle) = serve(vec![
            ("200 OK", "2".into()),
            ("200 OK", a.vault(&[(0xa1, "Github"), (0xa9, "Gitlab")])),
        ])
        .await;
        let done = m.sync_begin(a.id()).unwrap().run(&client).await;
        assert!(m.sync_apply(done).unwrap().changed);
        let seen = handle.await.unwrap();
        assert!(seen.iter().all(|(_, auth)| auth == "Bearer at-2"));
        assert_eq!(m.search("gitlab", None, 10).len(), 1);
    }

    /// Measures how long `sync_apply` holds the manager (and so the FFI mutex) for a
    /// changed vault of 10,000 login items with URIs: the vault write, the decryption
    /// of the summaries and the index rebuild. Run with
    /// `cargo test --release -p quickvault-core sync_apply_hold_time_10k -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "measurement, not a check"]
    async fn sync_apply_hold_time_10k() {
        const N: u128 = 10_000;
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        unlock(&mut m, &f.store(), &a);
        let names: Vec<String> = (0..N).map(|i| format!("Site {i}")).collect();
        let plain: Vec<(u128, &str)> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (0x1_0000 + i as u128, n.as_str()))
            .collect();
        let mut v: Value = serde_json::from_str(&a.vault(&plain)).unwrap();
        for (i, c) in v["ciphers"].as_array_mut().unwrap().iter_mut().enumerate() {
            c["login"]["uris"] = json!([
                { "uri": enc(&a.key, &format!("https://login.site{i}.example.com/")),
                  "match": null },
                { "uri": enc(&a.key, &format!("macapp://com.example.app{i}")),
                  "match": null },
            ]);
        }
        let body = v.to_string();
        let (client, _base, handle) = serve(vec![
            ("200 OK", token_json("at-2", "rt-2")),
            ("200 OK", "2".into()),
            ("200 OK", body),
        ])
        .await;
        let done = m.sync_begin(a.id()).unwrap().run(&client).await;
        handle.await.unwrap();
        let start = std::time::Instant::now();
        let out = m.sync_apply(done).unwrap();
        let held = start.elapsed();
        assert_eq!(out.items, N as usize);
        eprintln!(
            "sync_apply_hold_time_10k: {:.1} ms",
            held.as_secs_f64() * 1000.0
        );
    }
}
