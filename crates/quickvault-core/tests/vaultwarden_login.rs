mod common;

use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key, Kdf};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::Error;
use url::Url;

fn client(base: &Url) -> ApiClient {
    ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap())
}

async fn login_with(base: &Url, kdf: Kdf) {
    let email = common::unique_email();
    common::register_user(base, &email, "correct horse", kdf.clone())
        .await
        .unwrap();
    let api = client(base);
    let server_kdf = api.prelogin(&email).await.unwrap();
    assert_eq!(server_kdf, kdf);
    let mk = derive_master_key("correct horse", &email, &server_kdf).unwrap();
    let t = api
        .login_password(
            &email,
            &mk.password_hash("correct horse"),
            &DeviceIdentity::new_random(ClientId::Cli),
            None,
        )
        .await
        .unwrap();
    assert!(!t.access_token.is_empty());
    assert!(!t.refresh_token.is_empty());
    assert!(t.expires_in > 0);
    mk.decrypt_user_key(t.key.as_ref().unwrap()).unwrap();
    assert!(t.private_key.is_some());
}

#[tokio::test]
async fn password_login_returns_tokens_and_user_key() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    login_with(
        &base,
        Kdf::Pbkdf2 {
            iterations: 600_000,
        },
    )
    .await;
}

#[tokio::test]
async fn wrong_password_returns_invalid_credentials() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(
        &base,
        &email,
        "correct horse",
        Kdf::Pbkdf2 {
            iterations: 600_000,
        },
    )
    .await
    .unwrap();
    let api = client(&base);
    let kdf = api.prelogin(&email).await.unwrap();
    let mk = derive_master_key("wrong horse", &email, &kdf).unwrap();
    let r = api
        .login_password(
            &email,
            &mk.password_hash("wrong horse"),
            &DeviceIdentity::new_random(ClientId::Cli),
            None,
        )
        .await;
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
    use quickvault_core::api::identity::{SecondFactor, TwoFactorProvider};
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(
        &base,
        &email,
        "correct horse",
        Kdf::Pbkdf2 {
            iterations: 600_000,
        },
    )
    .await
    .unwrap();
    let api = client(&base);
    let kdf = api.prelogin(&email).await.unwrap();
    let mk = derive_master_key("correct horse", &email, &kdf).unwrap();
    let hash = mk.password_hash("correct horse");
    let device = DeviceIdentity::new_random(ClientId::Cli);

    // Enable TOTP through the server API (needs one plain login first).
    let plain = api
        .login_password(&email, &hash, &device, None)
        .await
        .unwrap();
    let secret = common::enable_totp(&base, &plain.access_token, &hash).await;

    // Without a code the server must ask for the second factor.
    match api.login_password(&email, &hash, &device, None).await {
        Err(Error::TwoFactorRequired(c)) => {
            assert!(c.providers.contains(&TwoFactorProvider::Authenticator));
        }
        other => panic!("expected TwoFactorRequired, got {other:?}"),
    }

    // The server rejects the code step used at activation (replay guard), so use the next step.
    let code = common::totp_code(&secret, common::unix_now() + 30);
    let second = SecondFactor::TwoFactor {
        provider: TwoFactorProvider::Authenticator,
        token: code.into(),
        remember: false,
    };
    let t = api
        .login_password(&email, &hash, &device, Some(&second))
        .await
        .unwrap();
    assert!(!t.access_token.is_empty());
    mk.decrypt_user_key(t.key.as_ref().unwrap()).unwrap();
}

#[tokio::test]
async fn api_key_login_then_decrypt_with_master_password() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(
        &base,
        &email,
        "correct horse",
        Kdf::Pbkdf2 {
            iterations: 600_000,
        },
    )
    .await
    .unwrap();
    let api = client(&base);
    let kdf = api.prelogin(&email).await.unwrap();
    let mk = derive_master_key("correct horse", &email, &kdf).unwrap();
    let hash = mk.password_hash("correct horse");
    let device = DeviceIdentity::new_random(ClientId::Cli);
    let plain = api
        .login_password(&email, &hash, &device, None)
        .await
        .unwrap();
    let (client_id, client_secret) = common::fetch_api_key(&base, &plain.access_token, &hash).await;
    assert!(client_id.starts_with("user."));

    let t = api
        .login_api_key(&client_id, &client_secret, &device)
        .await
        .unwrap();
    assert!(!t.access_token.is_empty());
    // Vaultwarden may omit `Key` on the API-key grant. Then fall back to the key from the
    // password login (same account, same protected user key).
    let protected = t
        .key
        .as_ref()
        .or(plain.key.as_ref())
        .expect("a protected user key");
    println!("API-key response carries Key: {}", t.key.is_some());
    mk.decrypt_user_key(protected).unwrap();
}

#[tokio::test]
async fn refresh_returns_new_access_token() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let email = common::unique_email();
    common::register_user(
        &base,
        &email,
        "correct horse",
        Kdf::Pbkdf2 {
            iterations: 600_000,
        },
    )
    .await
    .unwrap();
    let api = client(&base);
    let kdf = api.prelogin(&email).await.unwrap();
    let mk = derive_master_key("correct horse", &email, &kdf).unwrap();
    let device = DeviceIdentity::new_random(ClientId::Cli);
    let t = api
        .login_password(&email, &mk.password_hash("correct horse"), &device, None)
        .await
        .unwrap();
    let r = api.refresh(&t.refresh_token, &device).await.unwrap();
    assert!(!r.access_token.is_empty());
    assert!(r.expires_in > 0);
}

#[tokio::test]
async fn bad_api_key_returns_invalid_credentials() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let api = client(&base);
    let device = DeviceIdentity::new_random(ClientId::Cli);
    let r = api
        .login_api_key(
            &format!("user.{}", uuid::Uuid::new_v4()),
            "not-a-real-secret",
            &device,
        )
        .await;
    assert!(matches!(r, Err(Error::InvalidCredentials)), "{r:?}");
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
