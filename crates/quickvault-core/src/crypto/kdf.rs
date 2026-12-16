use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD, Engine};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto::{EncString, SymmetricKey};
use crate::{Error, Result};

/// Account KDF settings as stored on the Bitwarden server.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kdf {
    Pbkdf2 {
        iterations: u32,
    },
    Argon2id {
        iterations: u32,
        memory_mib: u32,
        parallelism: u32,
    },
}

/// 32-byte master key derived from the master password. Never leaves memory.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct MasterKey([u8; 32]);

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey(..)")
    }
}

pub fn derive_master_key(password: &str, email: &str, kdf: &Kdf) -> Result<MasterKey> {
    let salt = email.trim().to_lowercase();
    let mut out = [0u8; 32];
    match kdf {
        Kdf::Pbkdf2 { iterations } => {
            if *iterations == 0 {
                return Err(Error::Crypto("invalid PBKDF2 iterations"));
            }
            pbkdf2::pbkdf2_hmac::<Sha256>(
                password.as_bytes(),
                salt.as_bytes(),
                *iterations,
                &mut out,
            );
        }
        Kdf::Argon2id {
            iterations,
            memory_mib,
            parallelism,
        } => {
            let m_cost = memory_mib
                .checked_mul(1024)
                .ok_or(Error::Crypto("invalid Argon2 memory"))?;
            let params = Params::new(m_cost, *iterations, *parallelism, Some(32))
                .map_err(|_| Error::Crypto("invalid Argon2 parameters"))?;
            let salt_hash = Sha256::digest(salt.as_bytes());
            Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                .hash_password_into(password.as_bytes(), &salt_hash, &mut out)
                .map_err(|_| Error::Crypto("argon2 failure"))?;
        }
    }
    let key = MasterKey(out);
    out.zeroize();
    Ok(key)
}

/// Runs the (slow, memory-hungry) KDF on tokio's blocking pool.
pub async fn derive_master_key_async(
    password: Zeroizing<String>,
    email: String,
    kdf: Kdf,
) -> Result<MasterKey> {
    tokio::task::spawn_blocking(move || derive_master_key(&password, &email, &kdf))
        .await
        .map_err(|_| Error::Crypto("KDF task failed"))?
}

impl MasterKey {
    /// Server authentication hash: PBKDF2-HMAC-SHA256(master key, password, 1 round), base64.
    pub fn password_hash(&self, password: &str) -> Zeroizing<String> {
        let mut out = Zeroizing::new([0u8; 32]);
        pbkdf2::pbkdf2_hmac::<Sha256>(&self.0, password.as_bytes(), 1, &mut *out);
        let mut encoded = Zeroizing::new(String::with_capacity(44));
        STANDARD.encode_string(out.as_slice(), &mut encoded);
        encoded
    }

    /// Stretches the master key into a 64-byte key via HKDF-Expand-SHA256 ("enc" / "mac").
    pub fn stretch(&self) -> SymmetricKey {
        let hk = Hkdf::<Sha256>::from_prk(&self.0).expect("32 bytes is a valid PRK");
        let mut bytes = Zeroizing::new([0u8; 64]);
        hk.expand(b"enc", &mut bytes[..32])
            .expect("32 bytes is a valid length");
        hk.expand(b"mac", &mut bytes[32..])
            .expect("32 bytes is a valid length");
        SymmetricKey::from_bytes(&*bytes).expect("64 bytes")
    }

    /// Decrypts the protected user key (EncString type 2) with the stretched master key.
    pub fn decrypt_user_key(&self, protected: &EncString) -> Result<SymmetricKey> {
        let bytes = protected.decrypt(&self.stretch())?;
        SymmetricKey::from_bytes(&bytes)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn password_hash_is_zeroizing() {
        let mk = MasterKey(PBKDF2_KEY);
        let h: Zeroizing<String> = mk.password_hash("x");
        assert!(!h.is_empty());
    }

    use super::*;
    use crate::crypto::{EncString, SymmetricKey};
    use zeroize::Zeroizing;

    // Vectors below are copied verbatim from bitwarden/sdk-internal at commit
    // 9b1e9af821e049047232be0950faf9678073a686:
    //   crates/bitwarden-crypto/src/keys/kdf.rs        (test_master_key_derive_*)
    //   crates/bitwarden-crypto/src/keys/master_key.rs (test_password_hash_pbkdf2)
    //   crates/bitwarden-crypto/src/keys/utils.rs      (test_stretch_kdf_key)

    const PBKDF2_KEY: [u8; 32] = [
        31, 79, 104, 226, 150, 71, 177, 90, 194, 80, 172, 209, 17, 129, 132, 81, 138, 167, 69, 167,
        254, 149, 2, 27, 39, 197, 64, 42, 22, 195, 86, 75,
    ];

    #[test]
    fn pbkdf2_master_key_matches_bitwarden_vector() {
        let mk = derive_master_key(
            "67t9b5g67$%Dh89n",
            "test_key",
            &Kdf::Pbkdf2 { iterations: 10000 },
        )
        .unwrap();
        assert_eq!(mk.0, PBKDF2_KEY);
    }

    #[test]
    fn argon2id_master_key_matches_bitwarden_vector() {
        let kdf = Kdf::Argon2id {
            iterations: 4,
            memory_mib: 32,
            parallelism: 2,
        };
        let mk = derive_master_key("67t9b5g67$%Dh89n", "test_key", &kdf).unwrap();
        assert_eq!(
            mk.0,
            [
                207, 240, 225, 177, 162, 19, 163, 76, 98, 106, 179, 175, 224, 9, 17, 240, 20, 147,
                237, 47, 246, 150, 141, 184, 62, 225, 131, 242, 51, 53, 225, 242
            ]
        );
    }

    #[test]
    fn password_hash_matches_bitwarden_vector() {
        let kdf = Kdf::Pbkdf2 {
            iterations: 100_000,
        };
        for email in [
            "test@bitwarden.com",
            "TEST@bitwarden.com",
            " test@bitwarden.com",
        ] {
            let mk = derive_master_key("asdfasdf", email, &kdf).unwrap();
            assert_eq!(
                &*mk.password_hash("asdfasdf"),
                "wmyadRMyBZOH7P/a/ucTCbSghKgdzDpPqUnu/DAVtSw="
            );
        }
        let kdf = Kdf::Argon2id {
            iterations: 4,
            memory_mib: 32,
            parallelism: 2,
        };
        let mk = derive_master_key("asdfasdf", "test_salt", &kdf).unwrap();
        assert_eq!(
            &*mk.password_hash("asdfasdf"),
            "PR6UjYmjmppTYcdyTiNbAhPJuQQOmynKbdEl1oyi/iQ="
        );
    }

    #[test]
    fn stretch_matches_bitwarden_vector() {
        let stretched = MasterKey(PBKDF2_KEY).stretch();
        assert_eq!(
            stretched.enc,
            [
                111, 31, 178, 45, 238, 152, 37, 114, 143, 215, 124, 83, 135, 173, 195, 23, 142,
                134, 120, 249, 61, 132, 163, 182, 113, 197, 189, 204, 188, 21, 237, 96
            ]
        );
        assert_eq!(
            stretched.mac,
            [
                221, 127, 206, 234, 101, 27, 202, 38, 86, 52, 34, 28, 78, 28, 185, 16, 48, 61, 127,
                166, 209, 247, 194, 87, 232, 26, 48, 85, 193, 249, 179, 155
            ]
        );
    }

    #[test]
    fn master_key_normalizes_email() {
        let kdf = Kdf::Pbkdf2 { iterations: 5000 };
        let a = derive_master_key("pw", " Ali@Example.com ", &kdf).unwrap();
        let b = derive_master_key("pw", "ali@example.com", &kdf).unwrap();
        assert_eq!(a.password_hash("pw"), b.password_hash("pw"));
    }

    #[test]
    fn user_key_roundtrip_through_stretched_key() {
        let mk = derive_master_key("pw", "a@b.c", &Kdf::Pbkdf2 { iterations: 5000 }).unwrap();
        let user = SymmetricKey::generate();
        let protected = EncString::encrypt(&user.to_bytes(), &mk.stretch());
        assert_eq!(
            *mk.decrypt_user_key(&protected).unwrap().to_bytes(),
            *user.to_bytes()
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn kdf_runs_on_blocking_pool() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        // On a current_thread runtime the ticker task can only run while the test task
        // is suspended. If the KDF ran inline, the test task would never suspend before
        // the KDF returns, so the flag would still be false when we check it.
        let kdf = Kdf::Argon2id {
            iterations: 3,
            memory_mib: 256,
            parallelism: 4,
        };
        let ticked = Arc::new(AtomicBool::new(false));
        let flag = ticked.clone();
        let ticker = tokio::spawn(async move { flag.store(true, Ordering::SeqCst) });

        let mk = derive_master_key_async(Zeroizing::new("pw".into()), "a@b.c".into(), kdf).await;

        assert!(
            ticked.load(Ordering::SeqCst),
            "runtime was blocked while the KDF ran"
        );
        ticker.await.unwrap();
        assert!(mk.is_ok());
    }

    #[test]
    fn master_key_debug_hides_value() {
        assert_eq!(format!("{:?}", MasterKey(PBKDF2_KEY)), "MasterKey(..)");
    }
}
