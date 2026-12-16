//! TOTP code generation (RFC 6238) plus Steam Guard codes.
//!
//! Seed formats, as the Bitwarden clients accept them: an `otpauth://totp/...` URI, a
//! `steam://<base32>` URI, or plain base32 (case-insensitive, spaces and `=` optional).
//!
//! Steam Guard follows Bitwarden's SDK (bitwarden/sdk-internal, `crates/bitwarden-vault/src/totp.rs`,
//! `derive_steam_otp`): HMAC-SHA1, 30 s step, the 31-bit dynamic truncation of RFC 4226, then 5
//! characters taken from the alphabet `23456789BCDFGHJKMNPQRTVWXY` by repeated `% 26` and `/ 26`.

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use url::Url;
use zeroize::Zeroizing;

use crate::{Error, Result};

const STEAM_CHARS: &[u8; 26] = b"23456789BCDFGHJKMNPQRTVWXY";
const STEAM_DIGITS: u32 = 5;
const DEFAULT_PERIOD: u64 = 30;
const DEFAULT_DIGITS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TotpAlgorithm {
    Sha1,
    Sha256,
    Sha512,
}

/// Parsed TOTP parameters. The secret is wiped on drop and never shown by `Debug`.
pub struct TotpSpec {
    secret: Zeroizing<Vec<u8>>,
    algorithm: TotpAlgorithm,
    digits: u32,
    period: u64,
    steam: bool,
}

impl fmt::Debug for TotpSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TotpSpec")
            .field("secret", &"<redacted>")
            .field("algorithm", &self.algorithm)
            .field("digits", &self.digits)
            .field("period", &self.period)
            .field("steam", &self.steam)
            .finish()
    }
}

fn invalid() -> Error {
    Error::Protocol("invalid totp parameters")
}

/// Decode base32 (RFC 4648 alphabet). Like the Bitwarden clients, characters outside the
/// alphabet (spaces, `=`, `-`) are skipped and trailing partial bits are dropped.
fn decode_base32(input: &str) -> Result<Zeroizing<Vec<u8>>> {
    if !input.is_ascii() {
        return Err(invalid());
    }
    let mut out = Zeroizing::new(Vec::with_capacity(input.len() * 5 / 8));
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for c in input.bytes() {
        let v = match c.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => continue,
        };
        buffer = (buffer << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

fn spec_from_base32(secret: &str, steam: bool) -> Result<TotpSpec> {
    let secret = decode_base32(secret)?;
    if secret.is_empty() {
        return Err(invalid());
    }
    Ok(TotpSpec {
        secret,
        algorithm: TotpAlgorithm::Sha1,
        digits: if steam { STEAM_DIGITS } else { DEFAULT_DIGITS },
        period: DEFAULT_PERIOD,
        steam,
    })
}

pub fn parse_totp(seed: &str) -> Result<TotpSpec> {
    let seed = seed.trim();
    // Accepted transient secret copies: the Url query string and the HMAC state. Only the
    // decoded secret is held in `Zeroizing`.
    let has_prefix_ci = |p: &str| {
        seed.as_bytes()
            .get(..p.len())
            .is_some_and(|b| b.eq_ignore_ascii_case(p.as_bytes()))
    };
    if has_prefix_ci("steam://") {
        return spec_from_base32(seed.get("steam://".len()..).ok_or_else(invalid)?, true);
    }
    if !has_prefix_ci("otpauth://") {
        return spec_from_base32(seed, false);
    }
    let url = Url::parse(seed).map_err(|_| invalid())?;
    // `otpauth://totp/label`: the type is the host. Label and issuer are ignored.
    if !url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("totp"))
    {
        return Err(invalid());
    }
    let mut spec = None;
    let mut algorithm = TotpAlgorithm::Sha1;
    let mut digits = DEFAULT_DIGITS;
    let mut period = DEFAULT_PERIOD;
    for (key, value) in url.query_pairs() {
        match key.to_ascii_lowercase().as_str() {
            "secret" => spec = Some(decode_base32(&value)?),
            "algorithm" => {
                algorithm = match value.to_ascii_uppercase().as_str() {
                    "SHA1" => TotpAlgorithm::Sha1,
                    "SHA256" => TotpAlgorithm::Sha256,
                    "SHA512" => TotpAlgorithm::Sha512,
                    _ => return Err(invalid()),
                }
            }
            "digits" => digits = value.parse().map_err(|_| invalid())?,
            "period" => period = value.parse().map_err(|_| invalid())?,
            _ => {}
        }
    }
    let secret = spec.ok_or_else(invalid)?;
    if secret.is_empty() || !(1..=10).contains(&digits) || !(1..=300).contains(&period) {
        return Err(invalid());
    }
    Ok(TotpSpec {
        secret,
        algorithm,
        digits,
        period,
        steam: false,
    })
}

fn hmac_bytes(spec: &TotpSpec, counter: u64) -> Zeroizing<Vec<u8>> {
    let msg = counter.to_be_bytes();
    macro_rules! run {
        ($h:ty) => {{
            let mut mac = <Hmac<$h> as KeyInit>::new_from_slice(&spec.secret)
                .expect("hmac accepts any key length");
            mac.update(&msg);
            Zeroizing::new(mac.finalize().into_bytes().to_vec())
        }};
    }
    match spec.algorithm {
        TotpAlgorithm::Sha1 => run!(Sha1),
        TotpAlgorithm::Sha256 => run!(Sha256),
        TotpAlgorithm::Sha512 => run!(Sha512),
    }
}

pub fn totp_code(spec: &TotpSpec, unix_time: u64) -> Zeroizing<String> {
    let hash = hmac_bytes(spec, unix_time / spec.period);
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let binary = u32::from_be_bytes([
        hash[offset],
        hash[offset + 1],
        hash[offset + 2],
        hash[offset + 3],
    ]) & 0x7fff_ffff;
    if spec.steam {
        let mut code = binary as usize;
        let out: String = (0..spec.digits)
            .map(|_| {
                let c = STEAM_CHARS[code % STEAM_CHARS.len()] as char;
                code /= STEAM_CHARS.len();
                c
            })
            .collect();
        return Zeroizing::new(out);
    }
    let value = u64::from(binary) % 10u64.pow(spec.digits);
    Zeroizing::new(format!("{:0width$}", value, width = spec.digits as usize))
}

/// Seconds until the current code expires (1..=period).
pub fn seconds_remaining(spec: &TotpSpec, unix_time: u64) -> u64 {
    spec.period - unix_time % spec.period
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(secret: &[u8], algorithm: TotpAlgorithm) -> TotpSpec {
        TotpSpec {
            secret: Zeroizing::new(secret.to_vec()),
            algorithm,
            digits: 8,
            period: 30,
            steam: false,
        }
    }

    // RFC 6238 Appendix B test vectors (8 digits, step 30). Seeds per the RFC's reference
    // implementation: ASCII "1234567890" repeated, cut to 20 / 32 / 64 bytes.
    #[test]
    fn rfc6238_appendix_b_vectors() {
        let s1 = spec(b"12345678901234567890", TotpAlgorithm::Sha1);
        let s256 = spec(b"12345678901234567890123456789012", TotpAlgorithm::Sha256);
        let s512 = spec(
            b"1234567890123456789012345678901234567890123456789012345678901234",
            TotpAlgorithm::Sha512,
        );
        let rows: [(u64, &str, &str, &str); 6] = [
            (59, "94287082", "46119246", "90693936"),
            (1111111109, "07081804", "68084774", "25091201"),
            (1111111111, "14050471", "67062674", "99943326"),
            (1234567890, "89005924", "91819424", "93441116"),
            (2000000000, "69279037", "90698825", "38618901"),
            (20000000000, "65353130", "77737706", "47863826"),
        ];
        for (t, a, b, c) in rows {
            assert_eq!(totp_code(&s1, t).as_str(), a, "sha1 t={t}");
            assert_eq!(totp_code(&s256, t).as_str(), b, "sha256 t={t}");
            assert_eq!(totp_code(&s512, t).as_str(), c, "sha512 t={t}");
        }
    }

    #[test]
    fn otpauth_uri_parses_parameters() {
        let s = parse_totp(
            "otpauth://totp/Example:alice@x.com?secret=GEZDGNBVGY3TQOJQ&issuer=Example&algorithm=SHA256&digits=8&period=60",
        )
        .unwrap();
        assert_eq!(&**s.secret, b"1234567890");
        assert_eq!(s.algorithm, TotpAlgorithm::Sha256);
        assert_eq!((s.digits, s.period, s.steam), (8, 60, false));
        let d = parse_totp("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQ").unwrap();
        assert_eq!(
            (d.algorithm, d.digits, d.period),
            (TotpAlgorithm::Sha1, 6, 30)
        );
        assert!(parse_totp("otpauth://totp/x?issuer=a").is_err());
        assert!(parse_totp("otpauth://totp/x?secret=").is_err());
        assert!(parse_totp("otpauth://hotp/x?secret=GEZDGNBVGY3TQOJQ").is_err());
        assert!(parse_totp("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQ&algorithm=MD5").is_err());
    }

    #[test]
    fn plain_base32_with_spaces_and_lowercase_parses() {
        let a = parse_totp("gezd gnbv gy3t qojq").unwrap();
        let b = parse_totp("GEZDGNBVGY3TQOJQ====").unwrap();
        assert_eq!(&**a.secret, b"1234567890");
        assert_eq!(&**b.secret, b"1234567890");
        assert!(parse_totp("   ").is_err());
        assert!(parse_totp("").is_err());
    }

    #[test]
    fn steam_code_has_five_chars_from_steam_alphabet() {
        let s = parse_totp("steam://HXDMVJECJJWSRB3HWIZR4IFUGFTMXBOZ").unwrap();
        assert!(s.steam);
        let code = totp_code(&s, 1_672_531_200);
        assert_eq!(code.len(), 5);
        assert!(code.bytes().all(|c| STEAM_CHARS.contains(&c)));
        assert_eq!(totp_code(&s, 1_672_531_200), code);
        // Known vector from bitwarden/sdk-internal bitwarden-vault totp tests (2023-01-01T00:00:00Z).
        assert_eq!(code.as_str(), "7W6CJ");
    }

    #[test]
    fn invalid_digits_rejected() {
        for q in [
            "digits=0",
            "digits=11",
            "digits=x",
            "period=0",
            "period=301",
        ] {
            let e =
                parse_totp(&format!("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQ&{q}")).unwrap_err();
            assert!(
                matches!(e, Error::Protocol("invalid totp parameters")),
                "{q}"
            );
        }
        assert!(parse_totp("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQ&digits=10").is_ok());
    }

    #[test]
    fn seconds_remaining_counts_down() {
        let s = parse_totp("GEZDGNBVGY3TQOJQ").unwrap();
        assert_eq!(seconds_remaining(&s, 0), 30);
        assert_eq!(seconds_remaining(&s, 1), 29);
        assert_eq!(seconds_remaining(&s, 29), 1);
        assert_eq!(seconds_remaining(&s, 30), 30);
    }

    #[test]
    fn non_ascii_seed_is_error_not_panic() {
        // Byte 8 and byte 10 fall inside a multi-byte character.
        assert!(parse_totp("abcdefg\u{e9}").is_err());
        assert!(parse_totp("abcdefghi\u{e9}").is_err());
        assert!(parse_totp("\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}").is_err());
        assert!(parse_totp("steam://\u{e9}").is_err());
    }

    #[test]
    fn unicode_label_and_issuer_are_ignored() {
        let uri = "otpauth://totp/\u{15e}irket:ali@example.com?secret=JBSWY3DPEHPK3PXP&issuer=\u{15e}irket";
        let a = parse_totp(uri).unwrap();
        let b = parse_totp("JBSWY3DPEHPK3PXP").unwrap();
        assert_eq!(totp_code(&a, 1_700_000_000), totp_code(&b, 1_700_000_000));
        assert_eq!(&**a.secret, &**b.secret);
    }

    #[test]
    fn non_ascii_in_plain_secret_is_error() {
        assert!(parse_totp("abcdefg\u{e9}").is_err());
        assert!(parse_totp("JBSWY3DP\u{e9}EHPK3PXP").is_err());
        assert!(parse_totp("steam://JBSW\u{e9}Y3DP").is_err());
        assert!(parse_totp("otpauth://totp/x?secret=JBSW\u{e9}Y3DP").is_err());
    }

    #[test]
    fn debug_hides_secret() {
        let s = parse_totp("GEZDGNBVGY3TQOJQ").unwrap();
        let d = format!("{s:?}");
        assert!(!d.contains("GEZD") && !d.contains("49, 50") && d.contains("redacted"));
    }
}
