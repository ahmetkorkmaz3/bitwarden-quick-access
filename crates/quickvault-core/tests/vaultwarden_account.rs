//! `Account` against a local Vaultwarden (`QV_VAULTWARDEN_URL`, see scripts/vaultwarden-up.sh).

mod common;

use quickvault_core::account::Account;
use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key, Kdf};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::store::AccountStore;
use quickvault_core::vault::decrypt::{FieldRef, RevealPurpose};
use quickvault_core::Error;
use url::Url;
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

/// Registers a user with one item, logs in with QuickVault's device and makes the account.
async fn setup(base: &Url) -> (tempfile::TempDir, AccountStore, common::TestUser, Account) {
    let user = common::register_test_user(base).await;
    common::create_cipher(base, &user.access_token, &user.user_key, "First item", None).await;
    let dir = tempfile::tempdir().unwrap();
    let store = AccountStore::open(dir.path().join("qv")).unwrap();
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
    (dir, store, user, account)
}

fn names(a: &Account) -> Vec<String> {
    let mut v: Vec<String> = a
        .summaries()
        .unwrap()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn create_unlock_lock_cycle_offline() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, store, user, mut a) = setup(&base).await;
    assert_eq!(names(&a), ["First item"]);
    let before: Vec<_> = a.summaries().unwrap().iter().map(|s| s.id).collect();
    a.lock();
    assert!(matches!(a.summaries(), Err(Error::Locked)));

    // No network from here on: a fresh `Account` from the stored header.
    let header = store.list().unwrap().pop().unwrap();
    let mut b = Account::locked(header);
    assert!(matches!(
        b.unlock_with_password(&store, Zeroizing::new("wrong".into()))
            .await,
        Err(Error::InvalidCredentials)
    ));
    b.unlock_with_password(&store, Zeroizing::new(user.password.clone()))
        .await
        .unwrap();
    let after: Vec<_> = b.summaries().unwrap().iter().map(|s| s.id).collect();
    assert_eq!(before, after);
    assert_eq!(names(&b), ["First item"]);
    // A sync without a server keeps the vault open with the old data.
    assert!(matches!(
        b.sync(&store, &offline_client()).await,
        Err(Error::Network(_))
    ));
    assert_eq!(names(&b), ["First item"]);
}

#[tokio::test]
async fn sync_picks_up_new_item() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, store, user, mut a) = setup(&base).await;
    let api = client(&base);
    let out = a.sync(&store, &api).await.unwrap();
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
    let out = a.sync(&store, &api).await.unwrap();
    assert!(out.changed);
    assert_eq!((out.items, out.skipped, out.failed_orgs), (2, 0, 0));
    assert_eq!(names(&a), ["First item", "Second item"]);

    // The new item is in the encrypted cache: an offline unlock shows it.
    a.lock();
    a.unlock_with_password(&store, Zeroizing::new(user.password.clone()))
        .await
        .unwrap();
    assert_eq!(names(&a), ["First item", "Second item"]);
    // After an offline unlock the next sync gets a token with the stored refresh token.
    assert!(!a.sync(&store, &api).await.unwrap().changed);
}

#[tokio::test]
async fn sync_drops_trashed_item() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, store, user, mut a) = setup(&base).await;
    let api = client(&base);
    let second = common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "Second item",
        None,
    )
    .await;
    a.sync(&store, &api).await.unwrap();
    assert_eq!(names(&a), ["First item", "Second item"]);
    let id = a
        .summaries()
        .unwrap()
        .iter()
        .find(|s| s.name == "Second item")
        .unwrap()
        .id;

    common::trash_cipher(&base, &user.access_token, &second).await;
    let out = a.sync(&store, &api).await.unwrap();
    assert!(out.changed);
    assert_eq!((out.items, out.skipped), (1, 0));
    assert_eq!(names(&a), ["First item"]);
    assert!(matches!(
        a.reveal(id, FieldRef::Password, RevealPurpose::Copy, None),
        Err(Error::UnknownItem)
    ));
    // The cache keeps the trashed item out after an offline unlock too.
    a.lock();
    a.unlock_with_password(&store, Zeroizing::new(user.password.clone()))
        .await
        .unwrap();
    assert_eq!(names(&a), ["First item"]);
}

#[tokio::test]
async fn password_change_on_server_updates_header() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let (_dir, store, user, mut a) = setup(&base).await;
    let api = client(&base);
    let old_key = a.header().protected_user_key.clone();
    let new_password = "battery staple 2";
    common::change_password(&base, &user, &KDF, new_password).await;

    // Before a sync, the old password still unlocks offline.
    a.lock();
    a.unlock_with_password(&store, Zeroizing::new(user.password.clone()))
        .await
        .unwrap();

    // Vaultwarden 1.37.5 ends every session on a password change
    // (`User::reset_security_stamp` calls `Device::rotate_refresh_tokens_by_user`,
    // src/db/models/user.rs): the refresh fails and the vault stays open.
    assert!(matches!(
        a.sync(&store, &api).await,
        Err(Error::SessionExpired)
    ));
    assert!(a.is_unlocked());
    assert_eq!(names(&a), ["First item"]);
    assert_eq!(a.header().protected_user_key, old_key);

    // A new login with the new password, on the same device, resumes the session.
    let header = a.header().clone();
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
    a.resume_session(
        &store,
        &header.email,
        Zeroizing::new(new_password.into()),
        kdf,
        token,
    )
    .await
    .unwrap();

    // The sync runs and the header carries the new key.
    let out = a.sync(&store, &api).await.unwrap();
    assert!(out.changed);
    assert_ne!(a.header().protected_user_key, old_key);
    assert_eq!(&store.list().unwrap()[0], a.header());

    a.lock();
    assert!(matches!(
        a.unlock_with_password(&store, Zeroizing::new(user.password.clone()))
            .await,
        Err(Error::InvalidCredentials)
    ));
    a.unlock_with_password(&store, Zeroizing::new(new_password.into()))
        .await
        .unwrap();
    assert_eq!(names(&a), ["First item"]);
}
