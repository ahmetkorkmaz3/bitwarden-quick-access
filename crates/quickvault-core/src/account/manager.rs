//! All accounts of the user: one search index over the unlocked ones, and the idle lock.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;

use super::{Account, Clock};
use crate::api::environment::Region;
use crate::store::AccountStore;
use crate::vault::search::{Context, SearchHit, SearchIndex, UsageStats};
use crate::{Error, Result};

/// The lock timeout when the user has not chosen one.
const DEFAULT_TIMEOUT_MINUTES: u32 = 15;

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

/// Owns the accounts, the merged search index and the idle timers.
///
/// Every account starts locked. The caller unlocks one with `account_mut(id)` and then
/// calls `refresh_index(id)`; after a sync it calls `refresh_index` again.
pub struct AccountManager {
    store: AccountStore,
    clock: Arc<dyn Clock>,
    /// Sorted by email (case-insensitive), then id.
    accounts: Vec<Account>,
    index: SearchIndex,
    timeout_minutes: u32,
    /// Last activity (unix seconds) of each account that is unlocked.
    last_activity: HashMap<Uuid, u64>,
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

    /// Adds a new account (for example the one `Account::create_from_login` returned).
    ///
    /// The same region and user id, or the same account id, as a listed account is
    /// `AccountExists`. Then nothing of the listed account is touched; only the files of the
    /// rejected new account (a different id) are deleted, so no orphan stays on disk.
    pub async fn add(&mut self, account: Account) -> Result<Uuid> {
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
        }
        self.accounts.push(account);
        self.accounts.sort_by_key(sort_key);
        Ok(id)
    }

    /// Locks the account, removes its items from the index, then deletes its files. If the
    /// delete fails the account stays listed (locked) so the caller can try again.
    pub fn remove(&mut self, id: Uuid) -> Result<()> {
        let pos = self.position(id)?;
        self.accounts[pos].lock();
        self.index.remove_account(id);
        self.last_activity.remove(&id);
        self.store.remove(id)?;
        self.accounts.remove(pos);
        Ok(())
    }

    pub fn account_mut(&mut self, id: Uuid) -> Result<&mut Account> {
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
        let mut usage = UsageStats::new();
        for a in &self.accounts {
            if let Ok(u) = a.usage() {
                usage.merge(u);
            }
        }
        let mut hits = self
            .index
            .search(query, ctx, &usage, self.clock.now_unix(), limit);
        // An account locked behind the manager's back leaves stale items until the next tick.
        hits.retain(|h| {
            self.accounts
                .iter()
                .any(|a| a.id() == h.id.account && a.is_unlocked())
        });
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
    }

    /// Locks every account (sleep, screen lock, user switch).
    pub fn lock_all(&mut self) {
        for pos in 0..self.accounts.len() {
            let _ = self.accounts[pos].flush(&self.store);
            self.accounts[pos].lock();
        }
        self.index = SearchIndex::default();
        self.last_activity.clear();
    }

    /// The user's lock timeout in minutes (default 15). A policy may shorten it per account.
    pub fn set_timeout(&mut self, minutes: u32) {
        self.timeout_minutes = minutes;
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

    /// Locks the accounts that were idle longer than their effective timeout, which is the
    /// smaller of the user's setting and the account's policy maximum. Returns their ids.
    /// Locked accounts are skipped.
    pub fn tick(&mut self) -> Vec<Uuid> {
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
                expired.push(id);
            }
        }
        for id in stale {
            self.index.remove_account(id);
            self.last_activity.remove(&id);
        }
        for &id in &expired {
            self.lock(id);
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::policy::POLICY_MAXIMUM_VAULT_TIMEOUT;
    use crate::crypto::{derive_master_key, EncString, Kdf, SymmetricKey};
    use crate::device::ClientId;
    use crate::store::{AccountHeader, SealedState};
    use crate::vault::decrypt::ItemId;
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

    fn seed(
        store: &AccountStore,
        email: &str,
        user: u128,
        region: Region,
        items: &[(u128, &str)],
        policy_minutes: Option<u64>,
    ) -> Seed {
        let mk = derive_master_key(PASSWORD, email, &kdf()).unwrap();
        let key = SymmetricKey::generate();
        let protected = EncString::encrypt(&key.to_bytes(), &mk.stretch());
        let ciphers: Vec<Value> = items
            .iter()
            .map(|(id, name)| {
                json!({
                    "id": Uuid::from_u128(*id), "type": 1, "name": enc(&key, name),
                    "revisionDate": "2026-01-01T00:00:00Z",
                    "login": { "username": enc(&key, "u"), "password": enc(&key, "p") },
                })
            })
            .collect();
        let policies: Vec<Value> = policy_minutes
            .map(|m| {
                json!({
                    "id": Uuid::new_v4(), "organizationId": Uuid::new_v4(),
                    "type": POLICY_MAXIMUM_VAULT_TIMEOUT, "enabled": true,
                    "data": { "minutes": m },
                })
            })
            .into_iter()
            .collect();
        let sync = json!({
            "profile": { "id": Uuid::from_u128(user), "email": email,
                         "key": protected.to_string(), "organizations": [] },
            "ciphers": ciphers, "folders": [], "collections": [], "policies": policies,
        })
        .to_string();
        let header = AccountHeader {
            account_id: Uuid::new_v4(),
            user_id: Uuid::from_u128(user),
            region,
            email: email.to_string(),
            kdf: kdf(),
            protected_user_key: protected,
            client_id: ClientId::Cli,
            device_id: Uuid::new_v4(),
            last_sync_revision: Some(1),
        };
        store.save_vault(header.account_id, &sync, &key).unwrap();
        let sealed = SealedState {
            refresh_token: Zeroizing::new("rt".to_string()),
            usage: UsageStats::new(),
        };
        store.save_state(header.account_id, &sealed, &key).unwrap();
        store.save_header(&header).unwrap();
        Seed { header, key }
    }

    fn unlock(m: &mut AccountManager, store: &AccountStore, s: &Seed) {
        let id = s.header.account_id;
        m.account_mut(id)
            .unwrap()
            .unlock_with_user_key(store, s.key.clone())
            .unwrap();
        m.refresh_index(id).unwrap();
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

    #[tokio::test]
    async fn duplicate_account_is_rejected() {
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
        let err = m.add(Account::locked(dup.header)).await.unwrap_err();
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

    #[tokio::test]
    async fn adding_the_same_account_id_twice_keeps_its_files() {
        let f = Fixture::new();
        let (mut m, a, _) = two_accounts(&f);
        let err = m.add(Account::locked(a.header.clone())).await.unwrap_err();
        assert!(matches!(err, Error::AccountExists));
        assert!(dir_exists(&f, a.header.account_id));
    }

    #[tokio::test]
    async fn same_email_on_other_region_is_separate_account() {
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
        let id = m.add(Account::locked(other.header)).await.unwrap();
        assert_eq!(m.accounts().len(), 3);
        assert!(m.accounts().iter().any(|i| i.id == id));
    }

    #[tokio::test]
    async fn add_unlocked_account_indexes_it() {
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
        let id = m.add(acc).await.unwrap();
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
        let now = f.clock.now_unix();
        for _ in 0..10 {
            m.account_mut(b.header.account_id)
                .unwrap()
                .record_use(&store, item_b, now)
                .unwrap();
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
        assert_eq!(m.tick(), vec![a.header.account_id]);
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
        assert_eq!(m.tick(), vec![a.header.account_id]);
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
        assert_eq!(m.tick(), vec![a.header.account_id]);
        // Policy of 60 minutes is longer than the setting of 15: the setting wins.
        f.advance(10 * 60);
        let mut got = m.tick();
        got.sort();
        let mut want = vec![b.header.account_id, c.header.account_id];
        want.sort();
        assert_eq!(got, want);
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
}
