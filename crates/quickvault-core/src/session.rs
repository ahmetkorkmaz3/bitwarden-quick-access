//! In-memory key chain: the user key plus the decrypted organization keys.

use std::collections::HashMap;

use uuid::Uuid;

use crate::api::sync::{CipherRaw, Profile};
use crate::crypto::{decrypt_private_key, SymmetricKey};
use crate::{Error, Result};

/// Holds the user key and one key per organization. All keys are zeroed on drop.
pub struct KeyChain {
    user: SymmetricKey,
    orgs: HashMap<Uuid, SymmetricKey>,
    failed_orgs: Vec<Uuid>,
}

impl std::fmt::Debug for KeyChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyChain")
            .field("orgs", &self.orgs.len())
            .finish_non_exhaustive()
    }
}

impl KeyChain {
    /// Decrypts the account private key with `user_key`, then every organization key.
    /// An org whose key is missing or fails is skipped and listed in `failed_orgs`; if the private key
    /// is missing or fails, all orgs fail. The personal vault always works.
    pub fn build(user_key: SymmetricKey, profile: &Profile) -> Result<KeyChain> {
        let mut orgs = HashMap::new();
        let mut failed_orgs = Vec::new();
        if !profile.organizations.is_empty() {
            let private = profile
                .private_key
                .as_ref()
                .and_then(|p| decrypt_private_key(p, &user_key).ok());
            for org in &profile.organizations {
                let key = private.as_ref().and_then(|private| {
                    let bytes = org.key.as_ref()?.decrypt_rsa(private).ok()?;
                    SymmetricKey::from_bytes(&bytes).ok()
                });
                match key {
                    Some(k) => {
                        orgs.insert(org.id, k);
                    }
                    None => failed_orgs.push(org.id),
                }
            }
        }
        Ok(KeyChain {
            user: user_key,
            orgs,
            failed_orgs,
        })
    }

    /// Test chain with the given user key and organization keys (no RSA step).
    #[cfg(test)]
    pub(crate) fn for_tests(user: SymmetricKey, orgs: Vec<(Uuid, SymmetricKey)>) -> KeyChain {
        KeyChain {
            user,
            orgs: orgs.into_iter().collect(),
            failed_orgs: Vec::new(),
        }
    }

    /// The user key (the account's root key in memory).
    pub(crate) fn user_key(&self) -> &SymmetricKey {
        &self.user
    }

    /// Organizations whose key could not be decrypted.
    pub fn failed_orgs(&self) -> &[Uuid] {
        &self.failed_orgs
    }

    /// Key that decrypts the fields of `cipher`: the item key when the cipher has one
    /// (itself decrypted with the org or user key), else the org or user key.
    pub fn key_for(&self, cipher: &CipherRaw) -> Result<SymmetricKey> {
        let base = match cipher.organization_id {
            Some(id) => self
                .orgs
                .get(&id)
                .ok_or(Error::Crypto("missing organization key"))?,
            None => &self.user,
        };
        match &cipher.key {
            Some(item_key) => SymmetricKey::from_bytes(&item_key.decrypt(base)?),
            None => Ok(base.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::EncString;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use rsa::pkcs8::EncodePrivateKey;

    const ORG_A: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    const ORG_B: &str = "bbbbbbbb-0000-0000-0000-000000000002";

    struct Fixture {
        user_key: SymmetricKey,
        private: rsa::PrivateKey,
    }

    fn fixture() -> Fixture {
        Fixture {
            user_key: SymmetricKey::generate(),
            private: rsa::PrivateKey::new(&mut rand::rng(), 2048).unwrap(),
        }
    }

    fn wrap(f: &Fixture, key: &SymmetricKey) -> String {
        let ct = f
            .private
            .to_public_key()
            .oaep_encrypt::<sha1::Sha1>(&key.to_bytes())
            .unwrap();
        format!("4.{}", STANDARD.encode(ct))
    }

    fn protected_private(f: &Fixture) -> String {
        EncString::encrypt(f.private.to_pkcs8_der().unwrap().as_bytes(), &f.user_key).to_string()
    }

    fn profile(f: &Fixture, private: Option<String>, orgs: &[(&str, String)]) -> Profile {
        let orgs: Vec<_> = orgs
            .iter()
            .map(|(id, key)| serde_json::json!({"id": id, "name": "o", "key": key}))
            .collect();
        serde_json::from_value(serde_json::json!({
            "id": "11111111-2222-3333-4444-555555555555",
            "email": "a@b.c",
            "key": EncString::encrypt(b"x", &f.user_key).to_string(),
            "privateKey": private,
            "organizations": orgs,
        }))
        .unwrap()
    }

    fn cipher(
        name: &str,
        org: Option<&str>,
        item_key: Option<String>,
        key: &SymmetricKey,
    ) -> CipherRaw {
        serde_json::from_value(serde_json::json!({
            "id": "99999999-0000-0000-0000-000000000009",
            "organizationId": org,
            "type": 1,
            "name": EncString::encrypt(name.as_bytes(), key).to_string(),
            "key": item_key,
        }))
        .unwrap()
    }

    fn name(c: &CipherRaw, k: &SymmetricKey) -> String {
        c.name.decrypt_to_string(k).unwrap().to_string()
    }

    #[test]
    fn personal_cipher_without_orgs_skips_private_key() {
        let f = fixture();
        // Private key is absent and garbage: with no orgs it is never needed.
        for private in [
            None,
            Some(EncString::encrypt(b"not der", &f.user_key).to_string()),
        ] {
            let chain = KeyChain::build(f.user_key.clone(), &profile(&f, private, &[])).unwrap();
            assert!(chain.failed_orgs().is_empty());
            let c = cipher("p", None, None, &f.user_key);
            assert_eq!(name(&c, &chain.key_for(&c).unwrap()), "p");
        }
    }

    #[test]
    fn org_cipher_uses_org_key() {
        let f = fixture();
        let org_key = SymmetricKey::generate();
        let p = profile(
            &f,
            Some(protected_private(&f)),
            &[(ORG_A, wrap(&f, &org_key))],
        );
        let chain = KeyChain::build(f.user_key.clone(), &p).unwrap();
        let c = cipher("shared", Some(ORG_A), None, &org_key);
        assert_eq!(name(&c, &chain.key_for(&c).unwrap()), "shared");
    }

    #[test]
    fn org_cipher_with_org_absent_from_profile_errors() {
        let f = fixture();
        let chain = KeyChain::build(f.user_key.clone(), &profile(&f, None, &[])).unwrap();
        let c = cipher("x", Some(ORG_A), None, &SymmetricKey::generate());
        assert!(chain.key_for(&c).is_err());
    }

    #[test]
    fn item_key_is_used_for_personal_and_org_ciphers() {
        let f = fixture();
        let org_key = SymmetricKey::generate();
        let p = profile(
            &f,
            Some(protected_private(&f)),
            &[(ORG_A, wrap(&f, &org_key))],
        );
        let chain = KeyChain::build(f.user_key.clone(), &p).unwrap();

        let item = SymmetricKey::generate();
        let personal = cipher(
            "pk",
            None,
            Some(EncString::encrypt(&item.to_bytes(), &f.user_key).to_string()),
            &item,
        );
        assert_eq!(name(&personal, &chain.key_for(&personal).unwrap()), "pk");
        // The user key alone does not open the item key's fields.
        assert!(personal.name.decrypt_to_string(&f.user_key).is_err());

        let org_item = cipher(
            "ok",
            Some(ORG_A),
            Some(EncString::encrypt(&item.to_bytes(), &org_key).to_string()),
            &item,
        );
        assert_eq!(name(&org_item, &chain.key_for(&org_item).unwrap()), "ok");
    }

    #[test]
    fn item_key_that_fails_to_decrypt_errors() {
        let f = fixture();
        let chain = KeyChain::build(f.user_key.clone(), &profile(&f, None, &[])).unwrap();
        let item = SymmetricKey::generate();
        // Item key encrypted with an unrelated key.
        let wrong = EncString::encrypt(&item.to_bytes(), &SymmetricKey::generate()).to_string();
        let c = cipher("x", None, Some(wrong), &item);
        assert!(chain.key_for(&c).is_err());
        // Item key that decrypts but is not 64 bytes.
        let short = EncString::encrypt(b"short", &f.user_key).to_string();
        let c = cipher("x", None, Some(short), &item);
        assert!(chain.key_for(&c).is_err());
    }

    #[test]
    fn bad_org_key_is_skipped_and_others_still_work() {
        let f = fixture();
        let good = SymmetricKey::generate();
        // ORG_A: wrapped with a different RSA key, so it cannot be decrypted.
        let other = fixture();
        let bad = wrap(&other, &SymmetricKey::generate());
        let p = profile(
            &f,
            Some(protected_private(&f)),
            &[(ORG_A, bad), (ORG_B, wrap(&f, &good))],
        );
        let chain = KeyChain::build(f.user_key.clone(), &p).unwrap();
        assert_eq!(chain.failed_orgs(), &[ORG_A.parse::<Uuid>().unwrap()]);
        let a = cipher("a", Some(ORG_A), None, &good);
        assert!(chain.key_for(&a).is_err());
        let b = cipher("b", Some(ORG_B), None, &good);
        assert_eq!(name(&b, &chain.key_for(&b).unwrap()), "b");
        let personal = cipher("p", None, None, &f.user_key);
        assert_eq!(name(&personal, &chain.key_for(&personal).unwrap()), "p");
    }

    #[test]
    fn orgs_without_private_key_all_fail_but_personal_works() {
        let f = fixture();
        let org_key = SymmetricKey::generate();
        let p = profile(&f, None, &[(ORG_A, wrap(&f, &org_key))]);
        let chain = KeyChain::build(f.user_key.clone(), &p).unwrap();
        assert_eq!(chain.failed_orgs().len(), 1);
        let c = cipher("s", Some(ORG_A), None, &org_key);
        assert!(chain.key_for(&c).is_err());
        let personal = cipher("p", None, None, &f.user_key);
        assert_eq!(name(&personal, &chain.key_for(&personal).unwrap()), "p");
    }

    #[test]
    fn private_key_that_fails_to_decrypt_fails_all_orgs() {
        let f = fixture();
        let org_key = SymmetricKey::generate();
        let junk = EncString::encrypt(b"not der", &f.user_key).to_string();
        let p = profile(&f, Some(junk), &[(ORG_A, wrap(&f, &org_key))]);
        let chain = KeyChain::build(f.user_key.clone(), &p).unwrap();
        assert_eq!(chain.failed_orgs().len(), 1);
    }

    #[test]
    fn org_with_null_or_bad_key_fails_alone() {
        let f = fixture();
        let good = SymmetricKey::generate();
        let p: Profile = serde_json::from_value(serde_json::json!({
            "id": "11111111-2222-3333-4444-555555555555",
            "email": "a@b.c",
            "key": EncString::encrypt(b"x", &f.user_key).to_string(),
            "privateKey": protected_private(&f),
            "organizations": [
                {"id": ORG_A, "name": "a", "key": null},
                {"id": "cccccccc-0000-0000-0000-000000000003", "name": "c", "key": "not an encstring"},
                {"id": ORG_B, "name": "b", "key": wrap(&f, &good)},
            ],
        }))
        .unwrap();
        let chain = KeyChain::build(f.user_key.clone(), &p).unwrap();
        assert_eq!(chain.failed_orgs().len(), 2);
        assert!(chain
            .failed_orgs()
            .contains(&ORG_A.parse::<Uuid>().unwrap()));
        let b = cipher("b", Some(ORG_B), None, &good);
        assert_eq!(name(&b, &chain.key_for(&b).unwrap()), "b");
    }
}
