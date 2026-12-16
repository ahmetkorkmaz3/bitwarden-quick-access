//! Helpers for integration tests against a local Vaultwarden (see scripts/vaultwarden-up.sh).
#![allow(dead_code)]

use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use quickvault_core::crypto::{derive_master_key, EncString, Kdf, SymmetricKey};
use quickvault_core::{Error, Result};
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
use rsa::PrivateKey;
use url::Url;

/// `None` when `QV_VAULTWARDEN_URL` is not set. Tests then skip and say so.
pub fn vaultwarden_url() -> Option<Url> {
    match std::env::var("QV_VAULTWARDEN_URL") {
        Ok(v) if !v.trim().is_empty() => {
            Some(v.trim().parse().expect("QV_VAULTWARDEN_URL is a URL"))
        }
        _ => {
            println!("SKIPPED: QV_VAULTWARDEN_URL is not set");
            None
        }
    }
}

pub fn unique_email() -> String {
    format!("qv-{}@example.test", uuid::Uuid::new_v4().simple())
}

/// Registers a new account on the test server. Test use only.
pub async fn register_user(base: &Url, email: &str, password: &str, kdf: Kdf) -> Result<()> {
    register_inner(base, email, password, kdf).await.map(|_| ())
}

/// A registered and logged-in test account.
pub struct TestUser {
    pub email: String,
    pub password: String,
    pub access_token: String,
    pub user_key: SymmetricKey,
    pub public_key: rsa::PublicKey,
}

/// Registers a fresh account (PBKDF2) and logs in. Test use only.
pub async fn register_test_user(base: &Url) -> TestUser {
    use quickvault_core::api::{ApiClient, Environment, Region};
    use quickvault_core::device::{ClientId, DeviceIdentity};
    let email = unique_email();
    let password = "correct horse".to_string();
    let kdf = Kdf::Pbkdf2 {
        iterations: 600_000,
    };
    let (user_key, public_key) = register_inner(base, &email, &password, kdf.clone())
        .await
        .expect("register");
    let api = ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap());
    let mk = derive_master_key(&password, &email, &kdf).unwrap();
    let t = api
        .login_password(
            &email,
            &mk.password_hash(&password),
            &DeviceIdentity::new_random(ClientId::Cli),
            None,
        )
        .await
        .expect("login");
    TestUser {
        email,
        password,
        access_token: t.access_token.to_string(),
        user_key,
        public_key,
    }
}

async fn register_inner(
    base: &Url,
    email: &str,
    password: &str,
    kdf: Kdf,
) -> Result<(SymmetricKey, rsa::PublicKey)> {
    let master_key = derive_master_key(password, email, &kdf)?;
    let user_key = SymmetricKey::generate();
    let protected_key = EncString::encrypt(&user_key.to_bytes(), &master_key.stretch());

    let mut rng = rand::rng();
    let private = PrivateKey::new(&mut rng, 2048).expect("RSA key generation");
    let public_key = private.to_public_key();
    let public_der = public_key.to_public_key_der().expect("SPKI encoding");
    let private_der = private.to_pkcs8_der().expect("PKCS#8 encoding");
    let enc_private = enc_bytes(private_der.as_bytes(), &user_key);

    let (kdf_type, iterations, memory, parallelism) = match &kdf {
        Kdf::Pbkdf2 { iterations } => (0, *iterations, None, None),
        Kdf::Argon2id {
            iterations,
            memory_mib,
            parallelism,
        } => (1, *iterations, Some(*memory_mib), Some(*parallelism)),
    };
    // Legacy body (older Vaultwarden / Bitwarden: `key`, `keys`).
    let legacy_body = serde_json::json!({
        "email": email,
        "name": "QuickVault Test",
        "masterPasswordHash": master_key.password_hash(password).as_str(),
        "masterPasswordHint": null,
        "key": protected_key.to_string(),
        "keys": {
            "publicKey": STANDARD.encode(public_der.as_bytes()),
            "encryptedPrivateKey": enc_private,
        },
        "kdf": kdf_type,
        "kdfIterations": iterations,
        "kdfMemory": memory,
        "kdfParallelism": parallelism,
    });

    let http = reqwest::Client::new();
    let post = |path: &'static str, body: serde_json::Value| {
        let http = http.clone();
        let url = base.join(path).expect("register URL");
        async move {
            let resp = http
                .post(url)
                .header("Accept", "application/json")
                .json(&body)
                .send()
                .await
                .map_err(|e| Error::Network(e.without_url().to_string()))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            Ok::<(u16, String), Error>((status, text))
        }
    };
    let failed = |status: u16, text: &str| Error::Server {
        status,
        message: text.chars().take(300).collect(),
    };

    for path in ["identity/accounts/register", "api/accounts/register"] {
        let (status, text) = post(path, legacy_body.clone()).await?;
        if status == 404 {
            continue;
        }
        return if (200..300).contains(&status) {
            Ok((user_key, public_key))
        } else {
            Err(failed(status, &text))
        };
    }

    // Current Vaultwarden (1.37): the old endpoints are gone. With mail disabled the server
    // returns the verification token directly, then `register/finish` takes the flat body.
    let (status, text) = post(
        "identity/accounts/register/send-verification-email",
        serde_json::json!({ "email": email, "name": "QuickVault Test", "receiveMarketingEmails": false }),
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(failed(status, &text));
    }
    let token: String = serde_json::from_str(&text).map_err(|_| Error::Server {
        status,
        message: "unexpected verification response".into(),
    })?;
    let finish_body = serde_json::json!({
        "email": email,
        "emailVerificationToken": token,
        "masterPasswordHash": master_key.password_hash(password).as_str(),
        "masterPasswordHint": null,
        "userSymmetricKey": protected_key.to_string(),
        "userAsymmetricKeys": {
            "publicKey": STANDARD.encode(public_der.as_bytes()),
            "encryptedPrivateKey": enc_private,
        },
        "kdf": kdf_type,
        "kdfIterations": iterations,
        "kdfMemory": memory,
        "kdfParallelism": parallelism,
    });
    let (status, text) = post("identity/accounts/register/finish", finish_body).await?;
    if (200..300).contains(&status) {
        Ok((user_key, public_key))
    } else {
        Err(failed(status, &text))
    }
}

// ---- TOTP helpers (RFC 6238, SHA-1, 6 digits, 30 s) ----

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32_decode(s: &str) -> Vec<u8> {
    let (mut acc, mut bits, mut out) = (0u32, 0u32, Vec::new());
    for c in s.trim_end_matches('=').bytes() {
        let v = B32
            .iter()
            .position(|b| *b == c.to_ascii_uppercase())
            .expect("base32") as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

pub fn totp_code(secret: &[u8], unix_time: u64) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = <Hmac<sha1::Sha1> as KeyInit>::new_from_slice(secret).unwrap();
    mac.update(&(unix_time / 30).to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]);
    format!("{:06}", bin % 1_000_000)
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Enables TOTP for the user (access token from a prior login). Returns the raw secret.
pub async fn enable_totp(base: &Url, access_token: &str, password_hash: &str) -> Vec<u8> {
    let http = reqwest::Client::new();
    let call = |path: &'static str, body: serde_json::Value| {
        let req = http
            .post(base.join(path).unwrap())
            .bearer_auth(access_token)
            .json(&body);
        async move {
            let r = req.send().await.unwrap();
            let status = r.status();
            let text = r.text().await.unwrap();
            assert!(status.is_success(), "{path} failed with {status}");
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        }
    };
    let got = call(
        "api/two-factor/get-authenticator",
        serde_json::json!({ "masterPasswordHash": password_hash }),
    )
    .await;
    let key = got["authenticator"]["key"].as_str().unwrap().to_string();
    let uvt = got["userVerificationToken"].as_str().unwrap().to_string();
    let secret = base32_decode(&key);
    call(
        "api/two-factor/authenticator",
        serde_json::json!({
            "key": key,
            "token": totp_code(&secret, unix_now()),
            "userVerificationToken": uvt,
            "masterPasswordHash": password_hash,
        }),
    )
    .await;
    secret
}

/// Fetches the account API key (`client_id`, `client_secret`) from the test server. Test use only.
/// The client id is `user.<user id>`; the user id is the `sub` claim of the access token.
pub async fn fetch_api_key(
    base: &Url,
    access_token: &str,
    password_hash: &str,
) -> (String, String) {
    let sub = access_token
        .split('.')
        .nth(1)
        .and_then(|p| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(p)
                .ok()
        })
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["sub"].as_str().map(str::to_string))
        .expect("access token has a sub claim");
    let resp = reqwest::Client::new()
        .post(base.join("api/accounts/api-key").unwrap())
        .bearer_auth(access_token)
        .json(&serde_json::json!({ "masterPasswordHash": password_hash }))
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    assert!(status.is_success(), "api-key request failed with {status}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let secret = v["apiKey"]
        .as_str()
        .or_else(|| v["ApiKey"].as_str())
        .expect("apiKey in response")
        .to_string();
    (format!("user.{sub}"), secret)
}

// ---- vault item helpers (create items in the local test server only) ----

fn enc(plain: &str, key: &SymmetricKey) -> String {
    enc_bytes(plain.as_bytes(), key)
}

async fn post_ok(
    base: &Url,
    token: &str,
    path: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    let resp = reqwest::Client::new()
        .post(base.join(path).unwrap())
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    assert!(status.is_success(), "{path} failed with {status}: {text}");
    serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
}

/// A test organization: its id, symmetric key and default collection.
pub struct TestOrg {
    pub id: String,
    pub key: SymmetricKey,
    pub collection_id: String,
}

/// User id: the `sub` claim of the access token.
fn token_sub(access_token: &str) -> String {
    access_token
        .split('.')
        .nth(1)
        .and_then(|p| URL_SAFE_NO_PAD.decode(p).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["sub"].as_str().map(str::to_string))
        .expect("access token has a sub claim")
}

fn login_item(name: &str, key: &SymmetricKey, token: &str) -> serde_json::Value {
    serde_json::json!({
        // Required by Vaultwarden 1.37 (web client >= 2025.6.0 sends it).
        "encryptedFor": token_sub(token),
        "type": 1,
        "name": enc(name, key),
        "notes": null,
        "favorite": false,
        "reprompt": 0,
        "login": {
            "username": enc("user", key),
            "password": enc("hunter2", key),
            "totp": null,
            "uris": [{ "uri": enc("https://example.test", key), "match": null }],
        },
        "fields": [],
    })
}

/// Creates a login item and returns its id. With `org`, the item goes into the org's
/// collection and is encrypted with the org key (the way the web client does it).
pub async fn create_cipher(
    base: &Url,
    token: &str,
    user_key: &SymmetricKey,
    name: &str,
    org: Option<&TestOrg>,
) -> String {
    let created = match org {
        None => {
            post_ok(
                base,
                token,
                "api/ciphers",
                login_item(name, user_key, token),
            )
            .await
        }
        Some(org) => {
            let mut cipher = login_item(name, &org.key, token);
            cipher["organizationId"] = serde_json::json!(org.id);
            post_ok(
                base,
                token,
                "api/ciphers/create",
                serde_json::json!({ "cipher": cipher, "collectionIds": [org.collection_id] }),
            )
            .await
        }
    };
    created["id"]
        .as_str()
        .or_else(|| created["Id"].as_str())
        .expect("cipher id")
        .to_string()
}

/// Moves an item to the trash (soft delete). Vaultwarden 1.37.5:
/// `PUT /api/ciphers/<cipher_id>/delete` (`delete_cipher_put` in `src/api/core/ciphers.rs`,
/// `CipherDeleteOptions::SoftSingle`). Test use only.
pub async fn trash_cipher(base: &Url, token: &str, cipher_id: &str) {
    let path = format!("api/ciphers/{cipher_id}/delete");
    let resp = reqwest::Client::new()
        .put(base.join(&path).unwrap())
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = resp.status();
    assert!(status.is_success(), "{path} failed with {status}");
}

/// Creates a personal item whose fields are encrypted with a random item key. The item key
/// is stored in `key`, encrypted with the user key.
pub async fn create_cipher_with_item_key(
    base: &Url,
    token: &str,
    user_key: &SymmetricKey,
    name: &str,
) {
    let item_key = SymmetricKey::generate();
    let mut cipher = login_item(name, &item_key, token);
    cipher["key"] = serde_json::json!(enc_bytes(&item_key.to_bytes(), user_key));
    post_ok(base, token, "api/ciphers", cipher).await;
}

/// Creates an organization with one collection named "Default". Test use only.
pub async fn create_org(base: &Url, user: &TestUser, name: &str) -> TestOrg {
    let org_key = SymmetricKey::generate();
    let wrapped = user
        .public_key
        .oaep_encrypt::<sha1::Sha1>(&org_key.to_bytes())
        .expect("RSA-OAEP encrypt");
    let mut rng = rand::rng();
    let org_private = PrivateKey::new(&mut rng, 2048).expect("RSA key generation");
    let org_public_der = org_private
        .to_public_key()
        .to_public_key_der()
        .expect("SPKI encoding");
    let org_private_der = org_private.to_pkcs8_der().expect("PKCS#8 encoding");
    let created = post_ok(
        base,
        &user.access_token,
        "api/organizations",
        serde_json::json!({
            "name": name,
            "billingEmail": user.email,
            "collectionName": enc("Default", &org_key),
            "key": format!("4.{}", STANDARD.encode(wrapped)),
            "keys": {
                "publicKey": STANDARD.encode(org_public_der.as_bytes()),
                "encryptedPrivateKey": enc_bytes(org_private_der.as_bytes(), &org_key),
            },
            "planType": 0,
            "initiationPath": "QuickVault test",
        }),
    )
    .await;
    let id = created["id"]
        .as_str()
        .or_else(|| created["Id"].as_str())
        .expect("org id")
        .to_string();
    let cols = reqwest::Client::new()
        .get(
            base.join(&format!("api/organizations/{id}/collections"))
                .unwrap(),
        )
        .bearer_auth(&user.access_token)
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    let collection_id = cols["data"][0]["id"]
        .as_str()
        .or_else(|| cols["Data"][0]["Id"].as_str())
        .expect("collection id")
        .to_string();
    TestOrg {
        id,
        key: org_key,
        collection_id,
    }
}

fn enc_bytes(plain: &[u8], key: &SymmetricKey) -> String {
    EncString::encrypt(plain, key).to_string()
}

/// Changes the master password on the test server (Vaultwarden 1.37.5
/// `POST /api/accounts/password`, `ChangePassData` in `src/api/core/accounts.rs`: the legacy
/// form `masterPasswordHash` + `newMasterPasswordHash` + `key`). The user key stays the
/// same; only its wrap changes. Test use only.
pub async fn change_password(base: &Url, user: &TestUser, kdf: &Kdf, new_password: &str) {
    let old_mk = derive_master_key(&user.password, &user.email, kdf).unwrap();
    let new_mk = derive_master_key(new_password, &user.email, kdf).unwrap();
    let new_key = EncString::encrypt(&user.user_key.to_bytes(), &new_mk.stretch());
    post_ok(
        base,
        &user.access_token,
        "api/accounts/password",
        serde_json::json!({
            "masterPasswordHash": old_mk.password_hash(&user.password).as_str(),
            "newMasterPasswordHash": new_mk.password_hash(new_password).as_str(),
            "key": new_key.to_string(),
        }),
    )
    .await;
}
