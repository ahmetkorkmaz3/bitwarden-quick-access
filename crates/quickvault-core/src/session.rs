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
    pub fn build(user_key: SymmetricKey, profile: &Profile) -> Result<KeyChain> {
        let mut orgs = HashMap::new();
        if !profile.organizations.is_empty() {
            let protected = profile
                .private_key
                .as_ref()
                .ok_or(Error::Crypto("account has no private key"))?;
            let private = decrypt_private_key(protected, &user_key)?;
            for org in &profile.organizations {
                let bytes = org.key.decrypt_rsa(&private)?;
                orgs.insert(org.id, SymmetricKey::from_bytes(&bytes)?);
            }
        }
        Ok(KeyChain {
            user: user_key,
            orgs,
        })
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
