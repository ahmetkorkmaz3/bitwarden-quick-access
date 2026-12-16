use std::fmt;
use std::str::FromStr;

use aes::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, KeyInit, Mac};
use rand::Rng;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::crypto::SymmetricKey;
use crate::{Error, Result};

type HmacSha256 = Hmac<Sha256>;
type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;
type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

/// Bitwarden encrypted string: `<type>.<b64>|<b64>|<b64>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncString {
    AesCbc256HmacSha256 {
        iv: [u8; 16],
        data: Vec<u8>,
        mac: [u8; 32],
    },
    Rsa2048OaepSha1 {
        data: Vec<u8>,
    },
}

fn b64(s: &str) -> Result<Vec<u8>> {
    STANDARD
        .decode(s)
        .map_err(|_| Error::InvalidEncString("invalid base64"))
}

fn mac_for(key: &SymmetricKey, iv: &[u8], data: &[u8]) -> HmacSha256 {
    let mut m =
        <HmacSha256 as KeyInit>::new_from_slice(&key.mac).expect("hmac accepts any key length");
    m.update(iv);
    m.update(data);
    m
}

impl FromStr for EncString {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        let (ty, rest) = s
            .split_once('.')
            .ok_or_else(|| Error::InvalidEncString("missing type prefix"))?;
        let ty: u8 = ty
            .parse()
            .map_err(|_| Error::InvalidEncString("invalid type prefix"))?;
        let parts: Vec<&str> = rest.split('|').collect();
        match ty {
            2 => {
                if parts.len() != 3 {
                    return Err(Error::InvalidEncString("type 2 needs 3 parts"));
                }
                let iv: [u8; 16] = b64(parts[0])?
                    .try_into()
                    .map_err(|_| Error::InvalidEncString("iv must be 16 bytes"))?;
                let data = b64(parts[1])?;
                let mac: [u8; 32] = b64(parts[2])?
                    .try_into()
                    .map_err(|_| Error::InvalidEncString("mac must be 32 bytes"))?;
                Ok(EncString::AesCbc256HmacSha256 { iv, data, mac })
            }
            4 => {
                if parts.len() != 1 {
                    return Err(Error::InvalidEncString("type 4 needs 1 part"));
                }
                Ok(EncString::Rsa2048OaepSha1 {
                    data: b64(parts[0])?,
                })
            }
            // 0, 1: old AES modes. 3, 5, 6: other RSA modes. 7: COSE (v2 account
            // encryption, `Cose_Encrypt0_B64`).
            0 | 1 | 3 | 5 | 6 | 7 => Err(Error::UnsupportedEncType(ty)),
            _ => Err(Error::InvalidEncString("unknown type")),
        }
    }
}

impl<'de> serde::Deserialize<'de> for EncString {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        // Never echo the value: it may be a secret ciphertext.
        s.parse()
            .map_err(|_| serde::de::Error::custom("invalid EncString"))
    }
}

impl fmt::Display for EncString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncString::AesCbc256HmacSha256 { iv, data, mac } => write!(
                f,
                "2.{}|{}|{}",
                STANDARD.encode(iv),
                STANDARD.encode(data),
                STANDARD.encode(mac)
            ),
            EncString::Rsa2048OaepSha1 { data } => write!(f, "4.{}", STANDARD.encode(data)),
        }
    }
}

impl EncString {
    pub fn decrypt(&self, key: &SymmetricKey) -> Result<Zeroizing<Vec<u8>>> {
        match self {
            EncString::AesCbc256HmacSha256 { iv, data, mac } => {
                // Verify MAC (constant-time) before touching the ciphertext.
                mac_for(key, iv, data)
                    .verify_slice(mac)
                    .map_err(|_| Error::MacMismatch)?;
                let plain = Aes256CbcDec::new(&key.enc.into(), iv.into())
                    .decrypt_padded_vec::<Pkcs7>(data)
                    .map_err(|_| Error::Crypto("invalid padding"))?;
                Ok(Zeroizing::new(plain))
            }
            EncString::Rsa2048OaepSha1 { .. } => {
                Err(Error::Crypto("RSA EncString needs an RSA private key"))
            }
        }
    }

    pub fn decrypt_to_string(&self, key: &SymmetricKey) -> Result<Zeroizing<String>> {
        let bytes = self.decrypt(key)?;
        let s = std::str::from_utf8(&bytes).map_err(|_| Error::Crypto("not valid utf-8"))?;
        Ok(Zeroizing::new(s.to_owned()))
    }

    pub fn encrypt(plain: &[u8], key: &SymmetricKey) -> EncString {
        let mut iv = [0u8; 16];
        rand::rng().fill_bytes(&mut iv);
        let data =
            Aes256CbcEnc::new(&key.enc.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(plain);
        let mac: [u8; 32] = mac_for(key, &iv, &data).finalize().into_bytes().into();
        EncString::AesCbc256HmacSha256 { iv, data, mac }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::SymmetricKey;
    use crate::{Error, Result};

    #[test]
    fn roundtrip_type2() {
        let key = SymmetricKey::generate();
        let enc = EncString::encrypt(b"hello", &key);
        let s = enc.to_string();
        assert!(s.starts_with("2."));
        let parsed: EncString = s.parse().unwrap();
        assert_eq!(&*parsed.decrypt(&key).unwrap(), b"hello");
    }

    #[test]
    fn tampered_mac_is_rejected() {
        let key = SymmetricKey::generate();
        let mut s = EncString::encrypt(b"secret", &key).to_string();
        // Flip the first base64 char of the MAC segment. (The last char of a 32-byte
        // MAC is '=' padding; replacing it would break base64 instead of the MAC.)
        let idx = s.rfind('|').unwrap() + 1;
        let first = s.as_bytes()[idx] as char;
        s.replace_range(idx..=idx, if first == 'A' { "B" } else { "A" });
        let parsed: EncString = s.parse().unwrap();
        assert!(matches!(parsed.decrypt(&key), Err(Error::MacMismatch)));
    }

    #[test]
    fn wrong_key_is_rejected() {
        let enc = EncString::encrypt(b"x", &SymmetricKey::generate());
        assert!(matches!(
            enc.decrypt(&SymmetricKey::generate()),
            Err(Error::MacMismatch)
        ));
    }

    #[test]
    fn type0_is_unsupported() {
        let r: Result<EncString> = "0.AAAA|AAAA".parse();
        assert!(matches!(r, Err(Error::UnsupportedEncType(0))));
    }

    #[test]
    fn type7_cose_is_unsupported() {
        // Type 7: COSE (v2 account encryption). Not handled yet; say so clearly.
        let r: Result<EncString> = "7.AAAA".parse();
        assert!(matches!(r, Err(Error::UnsupportedEncType(7))), "{r:?}");
    }

    #[test]
    fn garbage_is_invalid() {
        assert!(matches!(
            "hello".parse::<EncString>(),
            Err(Error::InvalidEncString(_))
        ));
        assert!(matches!(
            "2.!!|!!|!!".parse::<EncString>(),
            Err(Error::InvalidEncString(_))
        ));
    }

    #[test]
    fn debug_does_not_leak_key() {
        let key = SymmetricKey::from_bytes(&[7u8; 64]).unwrap();
        assert_eq!(format!("{key:?}"), "SymmetricKey(..)");
    }
}
