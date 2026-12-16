//! The `Vault` object: all accounts of the user behind one lock.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use quickvault_core::account::{Account, AccountManager, SystemClock, TimeoutAction};
use quickvault_core::api::{ApiClient, Environment};
use quickvault_core::crypto::{derive_master_key_async, MasterKey, SymmetricKey};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::store::{load_or_create_device, AccountStore};
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::login::Login;
use crate::types::{
    account_uuid, detail, row, AccountView, FieldKey, ItemDetail, ItemRef, ItemRow, Purpose,
    SyncReport, TimedOut, TotpCode,
};

type SyncResult = Result<SyncReport, VaultError>;

/// All accounts of the user: unlock, search, reveal, sync, the idle lock.
///
/// Locking: the `AccountManager` sits behind a `std::sync::Mutex` that is never held
/// across an `.await`. The KDF and the network part of a sync run without it.
///
/// Sync: at most one sync per account runs at a time. A `sync` call for an account whose
/// sync is running waits for that sync and returns its result (no second request). The
/// sync runs as its own task, so a cancelled caller does not stop it half-way (a rotated
/// refresh token is always applied). `resume_session` for an account waits until no sync
/// of that account is running, and no sync of it starts while it runs.
#[derive(uniffi::Object)]
pub struct Vault {
    manager: Mutex<AccountManager>,
    /// A second handle on the same store root: a finished login writes the new account
    /// through it, without the manager's lock (the writes are async).
    pub(crate) login_store: AccountStore,
    /// The device identity of new logins (`<root>/device.json`).
    pub(crate) device: DeviceIdentity,
    /// The running sync of each account; its receiver gets the result.
    syncs: Mutex<HashMap<Uuid, watch::Receiver<Option<SyncResult>>>>,
    /// Per account: held by a running sync and by `resume_session`.
    gates: Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault").finish_non_exhaustive()
    }
}

/// A lock that a panic poisoned is still usable: every manager call leaves it consistent
/// or returns an error before it changes anything.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes the account's entry of the running syncs, also when the sync task panics.
struct SyncEntry<'a> {
    vault: &'a Vault,
    id: Uuid,
}

impl Drop for SyncEntry<'_> {
    fn drop(&mut self) {
        lock(&self.vault.syncs).remove(&self.id);
    }
}

impl Vault {
    fn manager(&self) -> MutexGuard<'_, AccountManager> {
        lock(&self.manager)
    }

    /// The email of each account (the account label of a row).
    fn labels(m: &AccountManager) -> HashMap<Uuid, String> {
        m.accounts().into_iter().map(|a| (a.id, a.email)).collect()
    }

    /// Adds a new account (a finished login) to the manager.
    pub(crate) fn manager_add(&self, account: Account) -> Result<Uuid, VaultError> {
        Ok(self.manager().add(account)?)
    }

    fn gate(&self, id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.gates).entry(id).or_default().clone()
    }

    /// The KDF of an account, without the manager's lock.
    async fn master_key(
        &self,
        id: Uuid,
        password: Zeroizing<String>,
    ) -> Result<MasterKey, VaultError> {
        let params = self.manager().unlock_params(id)?;
        Ok(derive_master_key_async(password, params.email, params.kdf).await?)
    }

    /// The receiver of the account's running sync; starts one when none runs.
    fn sync_receiver(self: &Arc<Self>, id: Uuid) -> watch::Receiver<Option<SyncResult>> {
        let mut syncs = lock(&self.syncs);
        if let Some(rx) = syncs.get(&id) {
            return rx.clone();
        }
        let (tx, rx) = watch::channel(None);
        syncs.insert(id, rx.clone());
        drop(syncs);
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let entry = SyncEntry { vault: &this, id };
            let result = this.run_sync(id).await;
            // A new call from here on starts a new sync; the waiting ones get this result.
            drop(entry);
            let _ = tx.send(Some(result));
        });
        rx
    }

    /// One sync: `sync_begin` under the lock, the network part without it, `sync_apply`
    /// under it again.
    async fn run_sync(&self, id: Uuid) -> SyncResult {
        let gate = self.gate(id);
        let _gate = gate.lock().await;
        let (job, region) = {
            let mut m = self.manager();
            let region = m
                .accounts()
                .into_iter()
                .find(|a| a.id == id)
                .ok_or(VaultError::UnknownAccount)?
                .region;
            (m.sync_begin(id)?, region)
        };
        let client = match Environment::from_region(&region) {
            Ok(env) => ApiClient::new(env),
            Err(e) => {
                // The job holds no token the server rotated yet: dropping it is safe.
                drop(job);
                return Err(e.into());
            }
        };
        let done = job.run(&client).await;
        Ok(self.manager().sync_apply(done)?.into())
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Vault {
    /// Opens (or creates) the store at `root_dir`; every account starts locked.
    #[uniffi::constructor]
    pub fn new(root_dir: String) -> Result<Arc<Vault>, VaultError> {
        let root = PathBuf::from(root_dir);
        let manager =
            AccountManager::load(AccountStore::open(root.clone())?, Box::new(SystemClock))?;
        let login_store = AccountStore::open(root.clone())?;
        let device = load_or_create_device(&root, ClientId::default())?;
        Ok(Arc::new(Vault {
            manager: Mutex::new(manager),
            login_store,
            device,
            syncs: Mutex::new(HashMap::new()),
            gates: Mutex::new(HashMap::new()),
        }))
    }

    pub fn accounts(&self) -> Vec<AccountView> {
        self.manager()
            .accounts()
            .into_iter()
            .map(AccountView::from)
            .collect()
    }

    /// Unlocks with the master password: the KDF input under the lock, the KDF without
    /// it, the unlock under it again. A wrong password is `InvalidCredentials`.
    pub async fn unlock_password(
        &self,
        account_id: String,
        password: String,
    ) -> Result<(), VaultError> {
        let password = Zeroizing::new(password);
        let id = account_uuid(&account_id)?;
        let key = self.master_key(id, password).await?;
        self.manager().unlock_with_master_key(id, &key)?;
        Ok(())
    }

    /// Unlocks with the user key bytes (the Touch ID path).
    pub fn unlock_user_key(&self, account_id: String, key: Vec<u8>) -> Result<(), VaultError> {
        let key = Zeroizing::new(key);
        let id = account_uuid(&account_id)?;
        let key = SymmetricKey::from_bytes(&key)?;
        self.manager().unlock_with_user_key(id, key)?;
        Ok(())
    }

    /// The user key bytes, for the Touch ID wrap. `Locked` when locked.
    pub fn export_user_key(&self, account_id: String) -> Result<Vec<u8>, VaultError> {
        let id = account_uuid(&account_id)?;
        let key = self.manager().export_user_key(id)?;
        Ok(key.to_vec())
    }

    pub fn lock(&self, account_id: String) -> Result<(), VaultError> {
        let id = account_uuid(&account_id)?;
        self.manager().lock(id);
        Ok(())
    }

    /// Locks every account (sleep, screen lock, user switch).
    pub fn lock_all(&self) {
        self.manager().lock_all();
    }

    /// Locks the account and deletes its files.
    pub fn remove_account(&self, account_id: String) -> Result<(), VaultError> {
        let id = account_uuid(&account_id)?;
        self.manager().remove(id)?;
        Ok(())
    }

    /// Syncs one account (see the type's documentation for the rules).
    pub async fn sync(self: Arc<Self>, account_id: String) -> Result<SyncReport, VaultError> {
        let id = account_uuid(&account_id)?;
        let mut rx = self.sync_receiver(id);
        let result = match rx.wait_for(Option::is_some).await {
            Ok(r) => r.clone(),
            // The sync task ended without a result (it panicked).
            Err(_) => None,
        };
        result.unwrap_or_else(|| Err(VaultError::other("sync stopped")))
    }

    /// Searches the unlocked accounts. Locked accounts give no rows.
    pub fn search(&self, query: String, limit: u32) -> Vec<ItemRow> {
        let m = self.manager();
        let labels = Self::labels(&m);
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        m.search(&query, None, limit)
            .into_iter()
            .filter_map(|hit| {
                let s = m.item(hit.id).ok()?;
                let label = labels.get(&hit.id.account).cloned().unwrap_or_default();
                Some(row(&s, label))
            })
            .collect()
    }

    /// The detail view of one item.
    pub fn item(&self, item: ItemRef) -> Result<ItemDetail, VaultError> {
        let id = item.to_id()?;
        let m = self.manager();
        let s = m.item(id)?;
        let label = Self::labels(&m).remove(&id.account).unwrap_or_default();
        Ok(detail(&s, label))
    }

    /// Decrypts one field. The returned text is a copy; the Rust value is wiped.
    pub fn reveal(
        &self,
        item: ItemRef,
        field: FieldKey,
        purpose: Purpose,
    ) -> Result<String, VaultError> {
        let id = item.to_id()?;
        let value = self.manager().reveal(id, field.into(), purpose.into())?;
        Ok(value.as_str().to_owned())
    }

    /// The current TOTP code of an item.
    pub fn totp(&self, item: ItemRef) -> Result<TotpCode, VaultError> {
        let id = item.to_id()?;
        let (code, left) = self.manager().totp(id)?;
        Ok(TotpCode {
            code: code.as_str().to_owned(),
            seconds_left: u32::try_from(left).unwrap_or(u32::MAX),
        })
    }

    /// Checks the master password again (reprompt items): a grant for a few minutes.
    pub async fn verify_password(
        &self,
        account_id: String,
        password: String,
    ) -> Result<(), VaultError> {
        let password = Zeroizing::new(password);
        let id = account_uuid(&account_id)?;
        let key = self.master_key(id, password).await?;
        self.manager().verify_master_key(id, &key)?;
        Ok(())
    }

    /// Checks the user key (the Touch ID path), with the same rules as `verify_password`.
    pub fn verify_user_key(&self, account_id: String, key: Vec<u8>) -> Result<(), VaultError> {
        let key = Zeroizing::new(key);
        let id = account_uuid(&account_id)?;
        let key = SymmetricKey::from_bytes(&key)?;
        self.manager().verify_user_key(id, &key)?;
        Ok(())
    }

    /// Counts one use of an item (ranks the search).
    pub fn record_use(&self, item: ItemRef) -> Result<(), VaultError> {
        let id = item.to_id()?;
        self.manager().record_use(id)?;
        Ok(())
    }

    /// User activity: restarts the idle timers.
    pub fn touch(&self) {
        self.manager().touch();
    }

    /// Locks (or logs out) the accounts that were idle too long. Call it about once a
    /// minute.
    pub fn tick(&self) -> Vec<TimedOut> {
        self.manager()
            .tick()
            .into_iter()
            .map(|(id, action)| TimedOut {
                account_id: id.to_string(),
                log_out: action == TimeoutAction::LogOut,
            })
            .collect()
    }

    /// The user's lock timeout. A policy may shorten it per account.
    pub fn set_timeout_minutes(&self, minutes: u32) {
        self.manager().set_timeout(minutes);
    }

    /// Takes the session of a finished login of the same user and the same device and
    /// server (for example after `SessionExpired`). The login is used up, also on error.
    pub async fn resume_session(
        &self,
        account_id: String,
        login: Arc<Login>,
    ) -> Result<(), VaultError> {
        let id = account_uuid(&account_id)?;
        let done = login.take_done().await?;
        let gate = self.gate(id);
        let _gate = gate.lock().await;
        self.manager().resume_session_with(id, done)?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::types::{FieldKey, Sensitivity};
    use quickvault_core::api::Region;
    use quickvault_core::crypto::{derive_master_key, EncString, Kdf};
    use quickvault_core::store::{AccountHeader, SealedState};
    use quickvault_core::vault::search::UsageStats;
    use serde_json::json;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub(crate) const PASSWORD: &str = "correct horse";
    const EMAIL: &str = "alice@example.test";
    const GITHUB: Uuid = Uuid::from_u128(0xa1);

    fn e(k: &SymmetricKey, s: &str) -> String {
        EncString::encrypt(s.as_bytes(), k).to_string()
    }

    /// Writes one account with a few items to the store at `root` (no server).
    pub(crate) fn seed(root: &Path, region: Region) -> Uuid {
        let store = AccountStore::open(root.to_path_buf()).unwrap();
        let kdf = Kdf::Pbkdf2 { iterations: 1000 };
        let mk = derive_master_key(PASSWORD, EMAIL, &kdf).unwrap();
        let k = SymmetricKey::generate();
        let protected = EncString::encrypt(&k.to_bytes(), &mk.stretch());
        let h = AccountHeader {
            account_id: Uuid::new_v4(),
            user_id: Uuid::from_u128(0x1234),
            region,
            email: EMAIL.to_string(),
            kdf,
            protected_user_key: protected.clone(),
            client_id: ClientId::Cli,
            device_id: Uuid::new_v4(),
            legacy_sync_revision: None,
        };
        let ciphers = json!([
            {
                "id": GITHUB, "type": 1, "name": e(&k, "Github"),
                "revisionDate": "2026-01-01T00:00:00Z",
                "notes": e(&k, "a note"),
                "login": {
                    "username": e(&k, "alice"), "password": e(&k, "S3cret-Pass!"),
                    "totp": e(&k, "JBSWY3DPEHPK3PXP"),
                    "uris": [{ "uri": e(&k, "https://github.com/login"), "match": null }],
                },
                "fields": [
                    { "type": 0, "name": e(&k, "Team"), "value": e(&k, "core") },
                    { "type": 1, "name": e(&k, "PIN"), "value": e(&k, "1234") },
                ],
            },
            {
                "id": Uuid::from_u128(0xa2), "type": 1, "name": e(&k, "Hidden"),
                "revisionDate": "2026-01-01T00:00:00Z", "viewPassword": false,
                "login": { "username": e(&k, "bob"), "password": e(&k, "pw") },
            },
            // A broken item: it is skipped, the rest still works.
            { "id": Uuid::from_u128(0xbad), "type": 1, "name": "2.not|valid|enc" },
        ]);
        let sync = json!({
            "profile": { "id": h.user_id, "email": EMAIL, "key": protected.to_string(),
                         "organizations": [] },
            "ciphers": ciphers, "folders": [], "collections": [], "policies": [],
        })
        .to_string();
        store.save_vault(h.account_id, &sync, &k).unwrap();
        let sealed = SealedState {
            refresh_token: Zeroizing::new("rt-old".to_string()),
            usage: UsageStats::new(),
            last_sync_revision: Some(100),
        };
        store.save_state(h.account_id, &sealed, &k).unwrap();
        store.save_header(&h).unwrap();
        h.account_id
    }

    fn github(account: Uuid) -> ItemRef {
        ItemRef {
            account_id: account.to_string(),
            cipher_id: GITHUB.to_string(),
        }
    }

    /// A server that answers every request with 500 after `delay`, and counts them.
    async fn slow_server(delay: Duration) -> (url::Url, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let _ = sock.read(&mut buf).await;
                    tokio::time::sleep(delay).await;
                    let body = "{}";
                    let resp = format!(
                        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (base, seen)
    }

    async fn wait_for_request(seen: &AtomicUsize, n: usize) {
        let start = Instant::now();
        while seen.load(Ordering::SeqCst) < n {
            assert!(start.elapsed() < Duration::from_secs(5), "no request");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[test]
    fn new_vault_on_empty_root_has_no_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("qv");
        let v = Vault::new(root.to_string_lossy().into_owned()).unwrap();
        assert!(v.accounts().is_empty());
        assert!(v.search(String::new(), 10).is_empty());
        assert!(v.tick().is_empty());
        // The device identity is kept for the next start.
        assert!(root.join("device.json").is_file());
        let again = Vault::new(root.to_string_lossy().into_owned()).unwrap();
        assert_eq!(again.device.id, v.device.id);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn bad_uuid_is_unknown_account() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        let bad = "not-a-uuid".to_string();
        let unlisted = Uuid::new_v4().to_string();
        for id in [&bad, &unlisted] {
            assert_eq!(
                v.unlock_password(id.clone(), "pw".into()).await,
                Err(VaultError::UnknownAccount)
            );
            assert_eq!(
                v.unlock_user_key(id.clone(), vec![0; 64]),
                Err(VaultError::UnknownAccount)
            );
            assert_eq!(
                v.export_user_key(id.clone()),
                Err(VaultError::UnknownAccount)
            );
            assert_eq!(
                v.remove_account(id.clone()),
                Err(VaultError::UnknownAccount)
            );
            assert_eq!(
                v.clone().sync(id.clone()).await,
                Err(VaultError::UnknownAccount)
            );
        }
        assert_eq!(v.lock(bad.clone()), Err(VaultError::UnknownAccount));
        let bad_item = ItemRef {
            account_id: bad.clone(),
            cipher_id: bad.clone(),
        };
        assert_eq!(v.item(bad_item.clone()), Err(VaultError::UnknownItem));
        assert_eq!(
            v.reveal(bad_item.clone(), FieldKey::Password, Purpose::Copy),
            Err(VaultError::UnknownItem)
        );
        assert_eq!(v.totp(bad_item.clone()), Err(VaultError::UnknownItem));
        assert_eq!(v.record_use(bad_item), Err(VaultError::UnknownItem));
        assert_eq!(v.item(github(Uuid::new_v4())), Err(VaultError::UnknownItem));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn search_on_locked_vault_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let id = seed(dir.path(), Region::Us);
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        let accounts = v.accounts();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].id, id.to_string());
        assert_eq!(accounts[0].server_label, "US");
        assert!(!accounts[0].unlocked);
        assert!(v.search("Github".into(), 10).is_empty());
        assert!(v.search(String::new(), 10).is_empty());
        assert_eq!(v.item(github(id)), Err(VaultError::Locked));
        // Unlocked: the item is found; locked again: gone.
        v.unlock_password(id.to_string(), PASSWORD.into())
            .await
            .unwrap();
        assert_eq!(v.search("Github".into(), 10).len(), 1);
        v.lock(id.to_string()).unwrap();
        assert!(v.search("Github".into(), 10).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unlocked_vault_shows_and_reveals_an_item() {
        let dir = tempfile::tempdir().unwrap();
        let id = seed(dir.path(), Region::Us);
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        assert_eq!(
            v.unlock_password(id.to_string(), "wrong".into()).await,
            Err(VaultError::InvalidCredentials)
        );
        v.unlock_password(id.to_string(), PASSWORD.into())
            .await
            .unwrap();
        assert!(v.accounts()[0].unlocked);
        let rows = v.search("Github".into(), 10);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.item, github(id));
        assert_eq!(r.account_label, EMAIL);
        assert_eq!(r.name, "Github");
        assert_eq!(r.subtitle.as_deref(), Some("alice"));
        assert_eq!(r.first_host.as_deref(), Some("github.com"));
        assert!(r.has_totp);

        let d = v.item(github(id)).unwrap();
        let keys: Vec<FieldKey> = d.fields.iter().map(|f| f.field).collect();
        assert_eq!(
            keys,
            [
                FieldKey::Username,
                FieldKey::Password,
                FieldKey::Totp,
                FieldKey::Uri { index: 0 },
                FieldKey::Notes,
                FieldKey::Custom { index: 0 },
                FieldKey::Custom { index: 1 },
            ]
        );
        let labels: Vec<&str> = d.fields.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels[0], "Username");
        assert_eq!(&labels[5..], ["Team", "PIN"]);
        assert_eq!(d.fields[1].sensitivity, Sensitivity::Password);
        assert_eq!(d.fields[6].sensitivity, Sensitivity::Password);
        assert!(d.fields.iter().all(|f| f.copyable));
        assert_eq!(d.uris.len(), 1);
        assert_eq!(d.uris[0].host.as_deref(), Some("github.com"));
        assert_eq!(
            v.reveal(github(id), FieldKey::Password, Purpose::Copy)
                .unwrap(),
            "S3cret-Pass!"
        );
        assert_eq!(
            v.reveal(github(id), FieldKey::Custom { index: 1 }, Purpose::Display)
                .unwrap(),
            "1234"
        );
        let code = v.totp(github(id)).unwrap();
        assert_eq!(code.code.len(), 6);
        assert!((1..=30).contains(&code.seconds_left));
        v.record_use(github(id)).unwrap();

        // "Hide password": the password can only be filled.
        let hidden = ItemRef {
            account_id: id.to_string(),
            cipher_id: Uuid::from_u128(0xa2).to_string(),
        };
        let d = v.item(hidden.clone()).unwrap();
        assert!(!d.view_password);
        assert!(!d.fields[1].copyable);
        assert_eq!(
            v.reveal(hidden.clone(), FieldKey::Password, Purpose::Copy),
            Err(VaultError::PasswordHidden)
        );
        assert_eq!(
            v.reveal(hidden, FieldKey::Password, Purpose::Fill).unwrap(),
            "pw"
        );

        // The Touch ID path: export, lock, unlock with the key.
        let key = v.export_user_key(id.to_string()).unwrap();
        v.lock_all();
        assert_eq!(v.export_user_key(id.to_string()), Err(VaultError::Locked));
        v.unlock_user_key(id.to_string(), key.clone()).unwrap();
        v.verify_user_key(id.to_string(), key).unwrap();
        v.verify_password(id.to_string(), PASSWORD.into())
            .await
            .unwrap();
        assert_eq!(v.search("Github".into(), 10).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sync_does_not_hold_lock_during_network() {
        let dir = tempfile::tempdir().unwrap();
        let (base, seen) = slow_server(Duration::from_millis(500)).await;
        let id = seed(dir.path(), Region::SelfHosted(base));
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        v.unlock_password(id.to_string(), PASSWORD.into())
            .await
            .unwrap();
        let sync = tokio::spawn(v.clone().sync(id.to_string()));
        // The request is at the server, its answer is held back.
        wait_for_request(&seen, 1).await;
        let start = Instant::now();
        let rows = v.search("Github".into(), 10);
        let took = start.elapsed();
        assert_eq!(rows.len(), 1);
        assert!(took < Duration::from_millis(50), "search took {took:?}");
        assert!(!sync.is_finished());
        // The server answered 500: the sync fails, the vault stays usable.
        assert!(matches!(
            sync.await.unwrap(),
            Err(VaultError::Server { status: 500, .. })
        ));
        assert_eq!(v.search("Github".into(), 10).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn concurrent_syncs_of_one_account_share_one_run() {
        let dir = tempfile::tempdir().unwrap();
        let (base, seen) = slow_server(Duration::from_millis(300)).await;
        let id = seed(dir.path(), Region::SelfHosted(base));
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        v.unlock_password(id.to_string(), PASSWORD.into())
            .await
            .unwrap();
        let first = tokio::spawn(v.clone().sync(id.to_string()));
        wait_for_request(&seen, 1).await;
        let second = tokio::spawn(v.clone().sync(id.to_string()));
        let (a, b) = (first.await.unwrap(), second.await.unwrap());
        assert!(a.is_err());
        assert_eq!(a, b);
        // One run: the failed first request is the only one.
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        // A later call starts a new run.
        let _ = v.clone().sync(id.to_string()).await;
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }
}
