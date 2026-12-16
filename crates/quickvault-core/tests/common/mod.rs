//! Helpers for integration tests against a local Vaultwarden (see scripts/vaultwarden-up.sh).
#![allow(dead_code)]

use base64::{engine::general_purpose::STANDARD, Engine};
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
    let master_key = derive_master_key(password, email, &kdf)?;
    let user_key = SymmetricKey::generate();
    let protected_key = EncString::encrypt(&user_key.to_bytes(), &master_key.stretch());

    let mut rng = rand::rng();
    let private = PrivateKey::new(&mut rng, 2048).expect("RSA key generation");
    let public_der = private
        .to_public_key()
        .to_public_key_der()
        .expect("SPKI encoding");
    let private_der = private.to_pkcs8_der().expect("PKCS#8 encoding");
    let enc_private = EncString::encrypt(private_der.as_bytes(), &user_key);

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
        "masterPasswordHash": master_key.password_hash(password),
        "masterPasswordHint": null,
        "key": protected_key.to_string(),
        "keys": {
            "publicKey": STANDARD.encode(public_der.as_bytes()),
            "encryptedPrivateKey": enc_private.to_string(),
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
            Ok(())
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
        "masterPasswordHash": master_key.password_hash(password),
        "masterPasswordHint": null,
        "userSymmetricKey": protected_key.to_string(),
        "userAsymmetricKeys": {
            "publicKey": STANDARD.encode(public_der.as_bytes()),
            "encryptedPrivateKey": enc_private.to_string(),
        },
        "kdf": kdf_type,
        "kdfIterations": iterations,
        "kdfMemory": memory,
        "kdfParallelism": parallelism,
    });
    let (status, text) = post("identity/accounts/register/finish", finish_body).await?;
    if (200..300).contains(&status) {
        Ok(())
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
