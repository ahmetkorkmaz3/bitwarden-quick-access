mod common;

use quickvault_core::account::{AccountManager, LoginFlow, LoginStep, SystemClock};
use quickvault_core::api::identity::TwoFactorProvider;
use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key, Kdf};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::store::{load_or_create_device, AccountStore};
use quickvault_core::Error;
use url::Url;
use zeroize::Zeroizing;

fn client(base: &Url) -> ApiClient {
    ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap())
}

fn flow_with(base: &Url, device: &DeviceIdentity) -> LoginFlow {
    LoginFlow::new(Region::SelfHosted(base.clone()), device.clone()).unwrap()
}

fn flow(base: &Url) -> LoginFlow {
    flow_with(base, &DeviceIdentity::new_random(ClientId::Cli))
}

fn pw(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_string())
}

fn pbkdf2() -> Kdf {
    Kdf::Pbkdf2 {
        iterations: 600_000,
    }
}

async fn login_with(base: &Url, kdf: Kdf) {
    let email = common::unique_email();
    common::register_user(base, &email, "correct horse", kdf.clone())
        .await
        .unwrap();
    let server_kdf = client(base).prelogin(&email).await.unwrap();
    assert_eq!(server_kdf, kdf);
    let mut flow = flow(base);
    let step = flow
        .start_password(&email, pw("correct horse"))
        .await
        .unwrap();
    assert_eq!(step, LoginStep::Done);
    let done = flow.into_done().unwrap();
    assert_eq!(done.kdf, kdf);
    let t = &done.token;
    assert!(!t.access_token.is_empty());
    assert!(!t.refresh_token.is_empty());
    assert!(t.expires_in > 0);
    done.master_key
        .decrypt_user_key(t.key.as_ref().unwrap())
        .unwrap();
    assert!(t.private_key.is_some());
}

#[tokio::test]
async fn password_login_returns_tokens_and_user_key() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    login_with(&base, pbkdf2()).await;
}

#[tokio::test]
async fn wrong_password_returns_invalid_credentials() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(&base, &email, "correct horse", pbkdf2())
        .await
        .unwrap();
    let r = flow(&base).start_password(&email, pw("wrong horse")).await;
    assert!(matches!(r, Err(Error::InvalidCredentials)), "{r:?}");
}

#[tokio::test]
async fn argon2id_account_logs_in() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    login_with(
        &base,
        Kdf::Argon2id {
            iterations: 3,
            memory_mib: 64,
            parallelism: 4,
        },
    )
    .await;
}

#[tokio::test]
async fn totp_two_factor_login() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(&base, &email, "correct horse", pbkdf2())
        .await
        .unwrap();
    let device = DeviceIdentity::new_random(ClientId::Cli);

    // Enable TOTP through the server API (needs one plain login first).
    let mut plain = flow_with(&base, &device);
    plain
        .start_password(&email, pw("correct horse"))
        .await
        .unwrap();
    let plain = plain.into_done().unwrap();
    let hash = plain.master_key.password_hash("correct horse");
    let secret = common::enable_totp(&base, &plain.token.access_token, &hash).await;

    // Without a code the server must ask for the second factor.
    let mut flow = flow_with(&base, &device);
    match flow.start_password(&email, pw("correct horse")).await {
        Ok(LoginStep::NeedsTwoFactor { providers, .. }) => {
            assert!(providers.contains(&TwoFactorProvider::Authenticator));
        }
        other => panic!("expected NeedsTwoFactor, got {other:?}"),
    }

    // The server rejects the code step used at activation (replay guard), so use the next step.
    let code = common::totp_code(&secret, common::unix_now() + 30);
    let step = flow
        .submit_two_factor(TwoFactorProvider::Authenticator, code.into())
        .await
        .unwrap();
    assert_eq!(step, LoginStep::Done);
    let done = flow.into_done().unwrap();
    assert!(!done.token.access_token.is_empty());
    done.master_key
        .decrypt_user_key(done.token.key.as_ref().unwrap())
        .unwrap();
}

#[tokio::test]
async fn api_key_login_then_decrypt_with_master_password() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(&base, &email, "correct horse", pbkdf2())
        .await
        .unwrap();
    let mk = derive_master_key("correct horse", &email, &pbkdf2()).unwrap();
    let hash = mk.password_hash("correct horse");
    let device = DeviceIdentity::new_random(ClientId::Cli);
    let mut plain = flow_with(&base, &device);
    plain
        .start_password(&email, pw("correct horse"))
        .await
        .unwrap();
    let plain = plain.into_done().unwrap();
    let (client_id, client_secret) =
        common::fetch_api_key(&base, &plain.token.access_token, &hash).await;
    assert!(client_id.starts_with("user."));

    let mut flow = flow_with(&base, &device);
    let step = flow
        .start_api_key(&client_id, pw(&client_secret))
        .await
        .unwrap();
    assert_eq!(step, LoginStep::NeedsMasterPassword);
    // The key logs in; only the master password decrypts. A wrong one is refused.
    assert!(matches!(
        flow.submit_master_password(pw("wrong horse")).await,
        Err(Error::InvalidCredentials)
    ));
    let step = flow
        .submit_master_password(pw("correct horse"))
        .await
        .unwrap();
    assert_eq!(step, LoginStep::Done);
    let done = flow.into_done().unwrap();
    assert!(!done.token.access_token.is_empty());
    assert!(done.email.eq_ignore_ascii_case(&email));
    assert_eq!(done.kdf, pbkdf2());
}

#[tokio::test]
async fn refresh_returns_new_access_token() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(&base, &email, "correct horse", pbkdf2())
        .await
        .unwrap();
    let device = DeviceIdentity::new_random(ClientId::Cli);
    let mut flow = flow_with(&base, &device);
    flow.start_password(&email, pw("correct horse"))
        .await
        .unwrap();
    let t = flow.into_done().unwrap().token;
    let r = client(&base)
        .refresh(&t.refresh_token, &device)
        .await
        .unwrap();
    assert!(!r.access_token.is_empty());
    assert!(r.expires_in > 0);
}

#[tokio::test]
async fn bad_api_key_returns_invalid_credentials() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let r = flow(&base)
        .start_api_key(
            &format!("user.{}", uuid::Uuid::new_v4()),
            pw("not-a-real-secret"),
        )
        .await;
    assert!(matches!(r, Err(Error::InvalidCredentials)), "{r:?}");
}

#[tokio::test]
async fn login_flow_password_creates_account() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher(&base, &user.access_token, &user.user_key, "GitHub", None).await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("qv");
    let device = load_or_create_device(&root, ClientId::Cli).unwrap();
    let mut flow = flow_with(&base, &device);
    let step = flow
        .start_password(&user.email, pw(&user.password))
        .await
        .unwrap();
    assert_eq!(step, LoginStep::Done);
    let store = AccountStore::open(root.clone()).unwrap();
    let mut m = AccountManager::load(
        AccountStore::open(root.clone()).unwrap(),
        Box::new(SystemClock),
    )
    .unwrap();
    let account = flow.finish(&store).await.unwrap();
    assert_eq!(account.header().device_id, device.id);
    let id = m.add(account).unwrap();
    assert_eq!(m.item_counts(id).unwrap().usable, 1);
    let hits = m.search("github", None, 10);
    assert_eq!(hits.len(), 1);
    assert_eq!(m.item(hits[0].id).unwrap().name, "GitHub");
    // The same device id on the next run.
    assert_eq!(
        load_or_create_device(&root, ClientId::Cli).unwrap().id,
        device.id
    );
}

// ---- sync and key chain ----

use quickvault_core::session::KeyChain;

async fn sync_for(base: &Url, user: &common::TestUser) -> quickvault_core::api::sync::SyncResponse {
    client(base).sync(&user.access_token).await.unwrap()
}

#[tokio::test]
async fn sync_decrypts_personal_cipher_name() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher(&base, &user.access_token, &user.user_key, "GitHub", None).await;
    let s = sync_for(&base, &user).await;
    assert_eq!(s.profile.email, user.email);
    assert_eq!(s.ciphers.len(), 1);
    let chain = KeyChain::build(user.user_key.clone(), &s.profile).unwrap();
    let c = &s.ciphers[0];
    assert!(c.organization_id.is_none());
    let key = chain.key_for(c).unwrap();
    assert_eq!(&*c.name.decrypt_to_string(&key).unwrap(), "GitHub");
}

#[tokio::test]
async fn sync_decrypts_org_cipher_name() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    let org = common::create_org(&base, &user, "QV Org").await;
    common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "Shared DB",
        Some(&org),
    )
    .await;
    let s = sync_for(&base, &user).await;
    assert_eq!(s.profile.organizations.len(), 1);
    assert_eq!(s.collections.len(), 1);
    let chain = KeyChain::build(user.user_key.clone(), &s.profile).unwrap();
    let c = &s.ciphers[0];
    assert_eq!(
        c.organization_id.map(|u| u.to_string()),
        Some(org.id.clone())
    );
    let key = chain.key_for(c).unwrap();
    assert_eq!(&*c.name.decrypt_to_string(&key).unwrap(), "Shared DB");
    // The user key must not open an org item.
    assert!(c.name.decrypt_to_string(&user.user_key).is_err());
}

#[tokio::test]
async fn cipher_with_item_key_decrypts() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher_with_item_key(&base, &user.access_token, &user.user_key, "Keyed").await;
    let s = sync_for(&base, &user).await;
    let chain = KeyChain::build(user.user_key.clone(), &s.profile).unwrap();
    let c = &s.ciphers[0];
    assert!(c.key.is_some());
    // The user key alone cannot read the name; the item key can.
    assert!(c.name.decrypt_to_string(&user.user_key).is_err());
    let key = chain.key_for(c).unwrap();
    assert_eq!(&*c.name.decrypt_to_string(&key).unwrap(), "Keyed");
}

#[tokio::test]
async fn sync_with_bad_token_is_server_error() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let r = client(&base).sync("not-a-token").await;
    assert!(matches!(r, Err(Error::Server { status: 401, .. })), "{r:?}");
}
