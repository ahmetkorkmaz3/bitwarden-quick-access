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
