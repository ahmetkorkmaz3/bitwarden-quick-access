use rand::Rng;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result};

/// 64-byte Bitwarden symmetric key: 32 bytes AES-256 encryption key + 32 bytes HMAC key.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SymmetricKey {
    pub(crate) enc: [u8; 32],
    pub(crate) mac: [u8; 32],
}

impl SymmetricKey {
    pub fn from_bytes(b: &[u8]) -> Result<SymmetricKey> {
        if b.len() != 64 {
            return Err(Error::Crypto("symmetric key must be 64 bytes"));
        }
        // Fill the key in place: no separate stack arrays that would outlive it.
        let mut key = SymmetricKey {
            enc: [0u8; 32],
            mac: [0u8; 32],
        };
        key.enc.copy_from_slice(&b[..32]);
        key.mac.copy_from_slice(&b[32..]);
        Ok(key)
    }

    pub fn generate() -> SymmetricKey {
        let mut bytes = Zeroizing::new([0u8; 64]);
        rand::rng().fill_bytes(&mut *bytes);
        SymmetricKey::from_bytes(&*bytes).expect("64 bytes")
    }

    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut v = Zeroizing::new(Vec::with_capacity(64));
        v.extend_from_slice(&self.enc);
        v.extend_from_slice(&self.mac);
        v
    }
}

impl std::fmt::Debug for SymmetricKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SymmetricKey(..)")
    }
}
