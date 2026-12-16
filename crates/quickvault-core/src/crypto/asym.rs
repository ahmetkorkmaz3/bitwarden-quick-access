//! RSA-OAEP (SHA-1) decryption for EncString type 4 (organization keys).

use rsa::pkcs8::DecodePrivateKey;
use zeroize::Zeroizing;

use super::{EncString, SymmetricKey};
use crate::{Error, Result};

/// RSA private key. Zeroed on drop (by the `rsa` crate) and hidden from `Debug`.
pub struct RsaPrivateKey(rsa::PrivateKey);

impl RsaPrivateKey {
    /// Parses a PKCS#8 DER private key.
    pub fn from_pkcs8_der(der: &[u8]) -> Result<RsaPrivateKey> {
        rsa::PrivateKey::from_pkcs8_der(der)
            .map(RsaPrivateKey)
            .map_err(|_| Error::Crypto("invalid RSA private key"))
    }
}

impl std::fmt::Debug for RsaPrivateKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RsaPrivateKey(..)")
    }
}

/// Decrypts the account private key (type 2 EncString of a PKCS#8 DER) with the user key.
pub fn decrypt_private_key(
    protected: &EncString,
    user_key: &SymmetricKey,
) -> Result<RsaPrivateKey> {
    let der = protected.decrypt(user_key)?;
    RsaPrivateKey::from_pkcs8_der(&der)
}

impl EncString {
    /// Decrypts a type 4 EncString (RSA-OAEP, SHA-1).
    pub fn decrypt_rsa(&self, key: &RsaPrivateKey) -> Result<Zeroizing<Vec<u8>>> {
        match self {
            EncString::Rsa2048OaepSha1 { data } => key
                .0
                .oaep_decrypt::<sha1::Sha1>(data)
                .map(Zeroizing::new)
                .map_err(|_| Error::Crypto("RSA decryption failed")),
            _ => Err(Error::Crypto("not an RSA EncString")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs8::EncodePrivateKey;

    fn keypair() -> (rsa::PrivateKey, RsaPrivateKey) {
        let mut rng = rand::rng();
        let private = rsa::PrivateKey::new(&mut rng, 2048).unwrap();
        let der = private.to_pkcs8_der().unwrap();
        let ours = RsaPrivateKey::from_pkcs8_der(der.as_bytes()).unwrap();
        (private, ours)
    }

    #[test]
    fn rsa_oaep_sha1_roundtrip() {
        let (private, ours) = keypair();
        let ct = private
            .to_public_key()
            .oaep_encrypt::<sha1::Sha1>(b"org key bytes")
            .unwrap();
        let s = format!(
            "4.{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &ct)
        );
        let enc: EncString = s.parse().unwrap();
        assert_eq!(&*enc.decrypt_rsa(&ours).unwrap(), b"org key bytes");
    }

    #[test]
    fn decrypt_rsa_rejects_type2_and_wrong_key() {
        let (private, ours) = keypair();
        let sym = EncString::encrypt(b"x", &SymmetricKey::generate());
        assert!(sym.decrypt_rsa(&ours).is_err());
        let (_, other) = keypair();
        let ct = private
            .to_public_key()
            .oaep_encrypt::<sha1::Sha1>(b"secret")
            .unwrap();
        assert!(EncString::Rsa2048OaepSha1 { data: ct }
            .decrypt_rsa(&other)
            .is_err());
    }

    #[test]
    fn private_key_roundtrip_through_user_key() {
        let (private, _) = keypair();
        let user_key = SymmetricKey::generate();
        let protected = EncString::encrypt(private.to_pkcs8_der().unwrap().as_bytes(), &user_key);
        let k = decrypt_private_key(&protected, &user_key).unwrap();
        assert_eq!(format!("{k:?}"), "RsaPrivateKey(..)");
        assert!(decrypt_private_key(&protected, &SymmetricKey::generate()).is_err());
    }
}
