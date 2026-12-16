//! `Account` and `AccountManager` against a local Vaultwarden (`QV_VAULTWARDEN_URL`, see
//! scripts/vaultwarden-up.sh). Everything after the login goes through the manager API.

mod common;

use quickvault_core::account::{Account, AccountManager, SyncOutcome, SystemClock};
use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key, derive_master_key_async, Kdf};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::store::{AccountHeader, AccountStore};
use quickvault_core::vault::decrypt::{FieldRef, ItemId, RevealPurpose};
use quickvault_core::{Error, Result};
use std::path::{Path, PathBuf};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

const KDF: Kdf = Kdf::Pbkdf2 {
    iterations: 600_000,
};

fn client(base: &Url) -> ApiClient {
    ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap())
}

/// A client whose server is gone: every call is a network error.
fn offline_client() -> ApiClient {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base: Url = format!("http://{}/", l.local_addr().unwrap())
        .parse()
        .unwrap();
    drop(l);
    client(&base)
}

fn manager(root: &Path) -> AccountManager {
    AccountManager::load(
        AccountStore::open(root.to_path_buf()).unwrap(),
        Box::new(SystemClock),
    )
    .unwrap()
}

fn stored_header(root: &Path) -> AccountHeader {
    AccountStore::open(root.to_path_buf())
        .unwrap()
        .list()
        .unwrap()
        .pop()
        .unwrap()
}

/// Registers a user with one item, logs in with QuickVault's device, makes the account and
/// adds it (unlocked) to a manager.
async fn setup(
    base: &Url,
) -> (
    tempfile::TempDir,
    PathBuf,
    common::TestUser,
    AccountManager,
    Uuid,
) {
    let user = common::register_test_user(base).await;
    common::create_cipher(base, &user.access_token, &user.user_key, "First item", None).await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("qv");
    let store = AccountStore::open(root.clone()).unwrap();
    let mut m = manager(&root);
    let api = client(base);
    let device = DeviceIdentity::new_random(ClientId::Cli);
    let mk = derive_master_key(&user.password, &user.email, &KDF).unwrap();
    let token = api
        .login_password(
            &user.email,
            &mk.password_hash(&user.password),
            &device,
            None,
        )
        .await
        .unwrap();
    let account = Account::create_from_login(
        &store,
        &api,
        Region::SelfHosted(base.clone()),
        &device,
        &user.email,
        KDF,
        &mk,
        token,
    )
    .await
    .unwrap();
    let id = m.add(account).unwrap();
    (dir, root, user, m, id)
}

/// The KDF runs without a borrow of the manager, as the app does it.
async fn unlock(m: &mut AccountManager, id: Uuid, password: &str) -> Result<()> {
    let p = m.unlock_params(id)?;
    let mk = derive_master_key_async(Zeroizing::new(password.to_string()), p.email, p.kdf).await?;
    m.unlock_with_master_key(id, &mk)
}

async fn sync(m: &mut AccountManager, id: Uuid, api: &ApiClient) -> Result<SyncOutcome> {
    let job = m.sync_begin(id)?;
    let done = job.run(api).await;
    m.sync_apply(done)
}

fn items(m: &AccountManager) -> Vec<ItemId> {
    let mut v: Vec<ItemId> = m.search("", None, 1000).iter().map(|h| h.id).collect();
    v.sort_by_key(|i| (i.account, i.cipher));
    v
}

fn names(m: &AccountManager) -> Vec<String> {
    let mut v: Vec<String> = items(m)
        .into_iter()
        .map(|i| m.item(i).unwrap().name.clone())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn create_unlock_lock_cycle_offline() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, root, user, mut m, id) = setup(&base).await;
    assert_eq!(names(&m), ["First item"]);
    let before = items(&m);
    m.lock(id);
    assert!(names(&m).is_empty());
    assert!(matches!(m.item(before[0]), Err(Error::Locked)));
    drop(m);

    // No network from here on: a fresh manager from the store.
    let mut m = manager(&root);
    assert!(matches!(
        unlock(&mut m, id, "wrong").await,
        Err(Error::InvalidCredentials)
    ));
    unlock(&mut m, id, &user.password).await.unwrap();
    assert_eq!(items(&m), before);
    assert_eq!(names(&m), ["First item"]);
    // A sync without a server keeps the vault open with the old data.
    assert!(matches!(
        sync(&mut m, id, &offline_client()).await,
        Err(Error::Network(_))
    ));
    assert_eq!(names(&m), ["First item"]);
}

#[tokio::test]
async fn sync_picks_up_new_item() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, _root, user, mut m, id) = setup(&base).await;
    let api = client(&base);
    let out = sync(&mut m, id, &api).await.unwrap();
    assert!(!out.changed, "nothing changed yet");
    assert_eq!(out.items, 1);

    common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "Second item",
        None,
    )
    .await;
    let out = sync(&mut m, id, &api).await.unwrap();
    assert!(out.changed);
    assert_eq!((out.items, out.skipped, out.failed_orgs), (2, 0, 0));
    assert_eq!(names(&m), ["First item", "Second item"]);

    // The new item is in the encrypted cache: an offline unlock shows it.
    m.lock(id);
    unlock(&mut m, id, &user.password).await.unwrap();
    assert_eq!(names(&m), ["First item", "Second item"]);
    // After an offline unlock the next sync gets a token with the stored refresh token.
    assert!(!sync(&mut m, id, &api).await.unwrap().changed);
}

#[tokio::test]
async fn sync_drops_trashed_item() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, _root, user, mut m, id) = setup(&base).await;
    let api = client(&base);
    let second = common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "Second item",
        None,
    )
    .await;
    sync(&mut m, id, &api).await.unwrap();
    assert_eq!(names(&m), ["First item", "Second item"]);
    let item = items(&m)
        .into_iter()
        .find(|i| m.item(*i).unwrap().name == "Second item")
        .unwrap();

    common::trash_cipher(&base, &user.access_token, &second).await;
    let out = sync(&mut m, id, &api).await.unwrap();
    assert!(out.changed);
    assert_eq!((out.items, out.skipped), (1, 0));
    assert_eq!(names(&m), ["First item"]);
    assert!(matches!(
        m.reveal(item, FieldRef::Password, RevealPurpose::Copy),
        Err(Error::UnknownItem)
    ));
    // The cache keeps the trashed item out after an offline unlock too.
    m.lock(id);
    unlock(&mut m, id, &user.password).await.unwrap();
    assert_eq!(names(&m), ["First item"]);
}

#[tokio::test]
async fn password_change_on_server_updates_header() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, root, user, mut m, id) = setup(&base).await;
    let api = client(&base);
    let old_key = stored_header(&root).protected_user_key;
    let new_password = "battery staple 2";
    common::change_password(&base, &user, &KDF, new_password).await;

    // Before a sync, the old password still unlocks offline.
    m.lock(id);
    unlock(&mut m, id, &user.password).await.unwrap();

    // Vaultwarden 1.37.5 ends every session on a password change
    // (`User::reset_security_stamp` calls `Device::rotate_refresh_tokens_by_user`,
    // src/db/models/user.rs): the refresh fails and the vault stays open.
    assert!(matches!(
        sync(&mut m, id, &api).await,
        Err(Error::SessionExpired)
    ));
    assert!(m.accounts()[0].unlocked);
    assert_eq!(names(&m), ["First item"]);
    assert_eq!(stored_header(&root).protected_user_key, old_key);
    drop(m);

    // A new login with the new password, on the same device, resumes the session. The
    // manager has no resume API yet (Plan 3 Task 3): an `Account` of the stored header
    // does it, then a fresh manager takes over.
    let header = stored_header(&root);
    let store = AccountStore::open(root.clone()).unwrap();
    let device = DeviceIdentity::with_id(header.device_id, header.client_id);
    let kdf = api.prelogin(&header.email).await.unwrap();
    let mk = derive_master_key(new_password, &header.email, &kdf).unwrap();
    let token = api
        .login_password(
            &header.email,
            &mk.password_hash(new_password),
            &device,
            None,
        )
        .await
        .unwrap();
    let mut a = Account::locked(header.clone());
    a.unlock_with_password(&store, Zeroizing::new(user.password.clone()))
        .await
        .unwrap();
    a.resume_session(
        &store,
        &header.email,
        Zeroizing::new(new_password.into()),
        kdf,
        token,
    )
    .await
    .unwrap();
    drop(a);

    // The sync runs and the header carries the new key.
    let mut m = manager(&root);
    unlock(&mut m, id, new_password).await.unwrap();
    let out = sync(&mut m, id, &api).await.unwrap();
    assert!(out.changed);
    assert_ne!(stored_header(&root).protected_user_key, old_key);

    m.lock(id);
    assert!(matches!(
        unlock(&mut m, id, &user.password).await,
        Err(Error::InvalidCredentials)
    ));
    unlock(&mut m, id, new_password).await.unwrap();
    assert_eq!(names(&m), ["First item"]);
}
