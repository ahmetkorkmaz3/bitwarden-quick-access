use std::str::FromStr;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use url::Url;
use zeroize::Zeroizing;

use super::client::{map_error, net_err, url_err, ApiClient, Grant};
use crate::crypto::kdf::Kdf;
use crate::crypto::EncString;
use crate::device::DeviceIdentity;
use crate::{Error, Result};

// KDF parameter limits.
//
// Minimums (client-side hard floor), verbatim from bitwarden/sdk-internal at commit
// 9b1e9af821e049047232be0950faf9678073a686, crates/bitwarden-crypto/src/keys/kdf.rs:
//   const PBKDF2_MIN_ITERATIONS: u32 = 5000;
//   const ARGON2ID_MIN_MEMORY: u32 = 16 * 1024;   // KiB, i.e. 16 MiB
//   const ARGON2ID_MIN_ITERATIONS: u32 = 2;
//   const ARGON2ID_MIN_PARALLELISM: u32 = 1;
//
// The SDK at that commit defines no maximums. Maximums come from the Bitwarden server,
// bitwarden/server (main, 1115778cd68190375a909d700483ba70c0d7e9bd),
// src/Core/KeyManagement/Kdf/KdfConstants.cs (RangeConstant(min, max, default)):
//   PBKDF2_ITERATIONS = (600_000, 2_000_000, 600_000)
//   ARGON2_ITERATIONS = (2, 10, 6)
//   ARGON2_MEMORY     = (15, 1024, 32)   // MiB
//   ARGON2_PARALLELISM= (1, 16, 4)
// The Argon2 memory minimum is the server value (15 MiB), which is below the SDK floor of
// 16 MiB: the server accepts 15 MiB accounts, so the client must be able to log in to them.
// The other server minimums are not used: older accounts may legitimately sit below them,
// and the SDK floor is what the official clients accept.
const PBKDF2_MIN_ITERATIONS: u32 = 5000;
const PBKDF2_MAX_ITERATIONS: u32 = 2_000_000;
const ARGON2ID_MIN_MEMORY_MIB: u32 = 15; // server KdfConstants.cs minimum
const ARGON2ID_MAX_MEMORY_MIB: u32 = 1024;
const ARGON2ID_MIN_ITERATIONS: u32 = 2;
const ARGON2ID_MAX_ITERATIONS: u32 = 10;
const ARGON2ID_MIN_PARALLELISM: u32 = 1;
const ARGON2ID_MAX_PARALLELISM: u32 = 16;

/// Server answer of `POST accounts/prelogin`. Field names may start upper or lower case.
#[derive(Debug, Deserialize)]
pub struct PreloginResponse {
    #[serde(alias = "Kdf")]
    kdf: u8,
    #[serde(rename = "kdfIterations", alias = "KdfIterations")]
    iterations: Option<u32>,
    #[serde(rename = "kdfMemory", alias = "KdfMemory")]
    memory: Option<u32>,
    #[serde(rename = "kdfParallelism", alias = "KdfParallelism")]
    parallelism: Option<u32>,
}

/// A `Kdf` from the numbered form the server uses (0 = PBKDF2, 1 = Argon2id), with the
/// same range checks as prelogin.
pub(crate) fn kdf_from_parts(
    kdf: u8,
    iterations: Option<u32>,
    memory: Option<u32>,
    parallelism: Option<u32>,
) -> Result<Kdf> {
    Kdf::try_from(PreloginResponse {
        kdf,
        iterations,
        memory,
        parallelism,
    })
}

fn in_range(v: u32, min: u32, max: u32) -> bool {
    (min..=max).contains(&v)
}

impl TryFrom<PreloginResponse> for Kdf {
    type Error = Error;

    fn try_from(r: PreloginResponse) -> Result<Kdf> {
        match r.kdf {
            0 => {
                let iterations = r
                    .iterations
                    .ok_or(Error::Crypto("missing PBKDF2 iterations"))?;
                if !in_range(iterations, PBKDF2_MIN_ITERATIONS, PBKDF2_MAX_ITERATIONS) {
                    return Err(Error::Crypto("PBKDF2 iterations out of range"));
                }
                Ok(Kdf::Pbkdf2 { iterations })
            }
            1 => {
                let iterations = r
                    .iterations
                    .ok_or(Error::Crypto("missing Argon2id iterations"))?;
                let memory_mib = r.memory.ok_or(Error::Crypto("missing Argon2id memory"))?;
                let parallelism = r
                    .parallelism
                    .ok_or(Error::Crypto("missing Argon2id parallelism"))?;
                if !in_range(iterations, ARGON2ID_MIN_ITERATIONS, ARGON2ID_MAX_ITERATIONS)
                    || !in_range(memory_mib, ARGON2ID_MIN_MEMORY_MIB, ARGON2ID_MAX_MEMORY_MIB)
                    || !in_range(
                        parallelism,
                        ARGON2ID_MIN_PARALLELISM,
                        ARGON2ID_MAX_PARALLELISM,
                    )
                {
                    return Err(Error::Crypto("Argon2id parameters out of range"));
                }
                Ok(Kdf::Argon2id {
                    iterations,
                    memory_mib,
                    parallelism,
                })
            }
            _ => Err(Error::Crypto("unknown KDF type")),
        }
    }
}

/// A two-factor provider as the server numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwoFactorProvider {
    Authenticator,
    Email,
    Duo,
    YubiKey,
    OrganizationDuo,
    WebAuthn,
    Other(u8),
}

impl TwoFactorProvider {
    pub fn from_id(id: u8) -> TwoFactorProvider {
        match id {
            0 => TwoFactorProvider::Authenticator,
            1 => TwoFactorProvider::Email,
            2 => TwoFactorProvider::Duo,
            3 => TwoFactorProvider::YubiKey,
            6 => TwoFactorProvider::OrganizationDuo,
            7 => TwoFactorProvider::WebAuthn,
            other => TwoFactorProvider::Other(other),
        }
    }

    pub fn id(&self) -> u8 {
        match self {
            TwoFactorProvider::Authenticator => 0,
            TwoFactorProvider::Email => 1,
            TwoFactorProvider::Duo => 2,
            TwoFactorProvider::YubiKey => 3,
            TwoFactorProvider::OrganizationDuo => 6,
            TwoFactorProvider::WebAuthn => 7,
            TwoFactorProvider::Other(n) => *n,
        }
    }
}

/// The server asked for a second factor. `raw` is the `TwoFactorProviders2` object
/// (Duo and WebAuthn data is read from it later).
///
/// When Email is offered, the server also sends `SsoEmail2faSessionToken` and the account
/// `Email` (bitwarden/server src/Identity/IdentityServer/RequestValidators/
/// TwoFactorAuthenticationValidator.cs). An SSO login has no password hash, so it needs
/// them to ask for the email code. `Debug` hides both.
#[derive(Clone, PartialEq)]
pub struct TwoFactorChallenge {
    pub providers: Vec<TwoFactorProvider>,
    pub raw: serde_json::Value,
    pub sso_email_session_token: Option<Zeroizing<String>>,
    pub email: Option<String>,
}

impl std::fmt::Debug for TwoFactorChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TwoFactorChallenge")
            .field("providers", &self.providers)
            .finish_non_exhaustive()
    }
}

impl TwoFactorChallenge {
    /// Reads the challenge from an error body. `None` when the body has no `TwoFactorProviders2`.
    pub(crate) fn from_body(body: &serde_json::Value) -> Option<TwoFactorChallenge> {
        let raw = body.get("TwoFactorProviders2")?;
        let map = raw.as_object()?;
        let mut providers: Vec<TwoFactorProvider> = map
            .keys()
            .filter_map(|k| k.parse::<u8>().ok())
            .map(TwoFactorProvider::from_id)
            .collect();
        providers.sort_by_key(TwoFactorProvider::id);
        let text = |key: &str| {
            body.get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        Some(TwoFactorChallenge {
            providers,
            raw: raw.clone(),
            sso_email_session_token: text("SsoEmail2faSessionToken").map(Zeroizing::new),
            email: text("Email"),
        })
    }
}

/// The extra proof sent with a repeated login request.
#[derive(Clone)]
pub enum SecondFactor {
    TwoFactor {
        provider: TwoFactorProvider,
        token: Zeroizing<String>,
        remember: bool,
    },
    NewDeviceOtp(Zeroizing<String>),
    /// A two-factor token and a new-device code in one request: the server can ask for
    /// the new-device code after the two-factor step, and the repeat needs both.
    Combined {
        provider: TwoFactorProvider,
        token: Zeroizing<String>,
        remember: bool,
        new_device_otp: Zeroizing<String>,
    },
}

impl SecondFactor {
    fn append_to(&self, form: &mut url::form_urlencoded::Serializer<'_, String>) {
        let two_factor = |form: &mut url::form_urlencoded::Serializer<'_, String>,
                          provider: &TwoFactorProvider,
                          token: &str,
                          remember: bool| {
            form.append_pair("twoFactorToken", token)
                .append_pair("twoFactorProvider", &provider.id().to_string())
                .append_pair("twoFactorRemember", if remember { "1" } else { "0" });
        };
        match self {
            SecondFactor::TwoFactor {
                provider,
                token,
                remember,
            } => two_factor(form, provider, token.as_str(), *remember),
            SecondFactor::NewDeviceOtp(otp) => {
                form.append_pair("newDeviceOtp", otp.as_str());
            }
            SecondFactor::Combined {
                provider,
                token,
                remember,
                new_device_otp,
            } => {
                two_factor(form, provider, token.as_str(), *remember);
                form.append_pair("newDeviceOtp", new_device_otp.as_str());
            }
        }
    }
}

impl std::fmt::Debug for SecondFactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecondFactor::TwoFactor {
                provider, remember, ..
            } => f
                .debug_struct("TwoFactor")
                .field("provider", provider)
                .field("remember", remember)
                .finish_non_exhaustive(),
            SecondFactor::NewDeviceOtp(_) => f.write_str("NewDeviceOtp(..)"),
            SecondFactor::Combined {
                provider, remember, ..
            } => f
                .debug_struct("Combined")
                .field("provider", provider)
                .field("remember", remember)
                .finish_non_exhaustive(),
        }
    }
}

#[derive(Deserialize)]
struct RawTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(rename = "Key", alias = "key")]
    key: Option<String>,
    #[serde(rename = "PrivateKey", alias = "privateKey")]
    private_key: Option<String>,
    #[serde(rename = "TwoFactorToken", alias = "twoFactorToken")]
    two_factor_token: Option<String>,
    #[serde(rename = "Kdf", alias = "kdf")]
    kdf: Option<u8>,
    #[serde(rename = "KdfIterations", alias = "kdfIterations")]
    kdf_iterations: Option<u32>,
    #[serde(rename = "KdfMemory", alias = "kdfMemory")]
    kdf_memory: Option<u32>,
    #[serde(rename = "KdfParallelism", alias = "kdfParallelism")]
    kdf_parallelism: Option<u32>,
}

/// Successful `connect/token` answer. Tokens are zeroed on drop and hidden from `Debug`.
pub struct TokenResponse {
    pub access_token: Zeroizing<String>,
    pub refresh_token: Zeroizing<String>,
    pub expires_in: u64,
    pub key: Option<EncString>,
    pub private_key: Option<EncString>,
    pub kdf: Option<Kdf>,
    pub two_factor_remember_token: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TokenResponse(..)")
    }
}

impl TryFrom<RawTokenResponse> for TokenResponse {
    type Error = Error;

    fn try_from(r: RawTokenResponse) -> Result<TokenResponse> {
        // A user key that does not parse fails the login. `UnsupportedEncType` (for example
        // 7, COSE) is kept so the caller can say why; other parse errors carry fixed text.
        let key = r.key.as_deref().map(EncString::from_str).transpose()?;
        // The private key is needed only for organizations: one that does not parse leaves
        // the personal vault working and makes every org fail on its own.
        let private_key = r
            .private_key
            .as_deref()
            .and_then(|s| EncString::from_str(s).ok());
        let kdf = match r.kdf {
            Some(kdf) => Some(Kdf::try_from(PreloginResponse {
                kdf,
                iterations: r.kdf_iterations,
                memory: r.kdf_memory,
                parallelism: r.kdf_parallelism,
            })?),
            None => None,
        };
        Ok(TokenResponse {
            access_token: Zeroizing::new(r.access_token),
            refresh_token: Zeroizing::new(r.refresh_token),
            expires_in: r.expires_in,
            key,
            private_key,
            kdf,
            two_factor_remember_token: r.two_factor_token.map(Zeroizing::new),
        })
    }
}

impl ApiClient {
    /// Fetches the account KDF settings. Tries the identity server first and falls back
    /// to the API server on 404 (older Vaultwarden).
    pub async fn prelogin(&self, email: &str) -> Result<Kdf> {
        let body = serde_json::json!({ "email": email });
        let primary = self
            .env
            .identity
            .join("accounts/prelogin")
            .map_err(url_err)?;
        let fallback = self.env.api.join("accounts/prelogin").map_err(url_err)?;
        let mut resp = self.post_json(primary, &body).await?;
        if resp.status().as_u16() == 404 {
            resp = self.post_json(fallback, &body).await?;
        }
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(net_err)?;
        if !(200..300).contains(&status) {
            return Err(map_error(status, &text, None));
        }
        let parsed: PreloginResponse = serde_json::from_str(&text)
            .map_err(|_| Error::Protocol("invalid prelogin response"))?;
        Kdf::try_from(parsed)
    }

    /// Password grant against `identity/connect/token`. Pass `second` on the repeat request
    /// after `Error::TwoFactorRequired` or `Error::NewDeviceVerificationRequired`.
    pub async fn login_password(
        &self,
        email: &str,
        password_hash: &str,
        device: &DeviceIdentity,
        second: Option<&SecondFactor>,
    ) -> Result<TokenResponse> {
        let device_type = device.device_type.to_string();
        let device_id = device.id.to_string();
        // The body holds the password hash: keep it in zeroing memory. The serializer is
        // not `Send`, so it lives in this block only and never crosses an `.await`.
        let body = {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "password")
                .append_pair("username", email)
                .append_pair("password", password_hash)
                .append_pair("scope", "api offline_access")
                .append_pair("client_id", device.client_id.as_str())
                .append_pair("deviceType", &device_type)
                .append_pair("deviceIdentifier", &device_id)
                .append_pair("deviceName", &device.name);
            if let Some(second) = second {
                second.append_to(&mut form);
            }
            Zeroizing::new(form.finish())
        };
        let auth_email = URL_SAFE_NO_PAD.encode(email.as_bytes());
        self.post_token_form(
            Grant::Password,
            body,
            &device_type,
            Some(("Auth-Email", &auth_email)),
        )
        .await
    }

    /// API-key grant (`client_credentials`). `client_id` has the form `user.<uuid>`.
    pub async fn login_api_key(
        &self,
        client_id: &str,
        client_secret: &str,
        device: &DeviceIdentity,
    ) -> Result<TokenResponse> {
        let device_type = device.device_type.to_string();
        let device_id = device.id.to_string();
        // The body holds the API secret: keep it in zeroing memory. The serializer (not
        // `Send`) stays in the block.
        let body = {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "client_credentials")
                .append_pair("client_id", client_id)
                .append_pair("client_secret", client_secret)
                .append_pair("scope", "api")
                .append_pair("deviceType", &device_type)
                .append_pair("deviceIdentifier", &device_id)
                .append_pair("deviceName", &device.name);
            Zeroizing::new(form.finish())
        };
        self.post_token_form(
            Grant::ApiKey,
            body,
            &device_type,
            None,
        )
        .await
    }

    /// Authorization-code grant after SSO. `redirect_port` is the port of the callback
    /// listener: the server checks that `redirect_uri` matches the one used to get `code`.
    pub async fn login_sso_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_port: u16,
        device: &DeviceIdentity,
    ) -> Result<TokenResponse> {
        self.login_sso_code_with(code, verifier, redirect_port, device, None)
            .await
    }

    /// [`ApiClient::login_sso_code`] with a second factor, for the repeat request after
    /// `Error::TwoFactorRequired` or `Error::NewDeviceVerificationRequired`. The official
    /// clients send the same code again in the repeat request.
    pub async fn login_sso_code_with(
        &self,
        code: &str,
        verifier: &str,
        redirect_port: u16,
        device: &DeviceIdentity,
        second: Option<&SecondFactor>,
    ) -> Result<TokenResponse> {
        let device_type = device.device_type.to_string();
        let device_id = device.id.to_string();
        // The serializer (not `Send`) stays in the block.
        let body = {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("code_verifier", verifier)
                .append_pair("redirect_uri", &super::sso::redirect_uri(redirect_port))
                .append_pair("scope", "api offline_access")
                .append_pair("client_id", device.client_id.as_str())
                .append_pair("deviceType", &device_type)
                .append_pair("deviceIdentifier", &device_id)
                .append_pair("deviceName", &device.name);
            if let Some(second) = second {
                second.append_to(&mut form);
            }
            Zeroizing::new(form.finish())
        };
        self.post_token_form(
            Grant::SsoCode,
            body,
            &device_type,
            None,
        )
        .await
    }

    /// Refresh-token grant. The new answer carries a new refresh token: store it.
    pub async fn refresh(
        &self,
        refresh_token: &str,
        device: &DeviceIdentity,
    ) -> Result<TokenResponse> {
        let device_type = device.device_type.to_string();
        // The serializer (not `Send`) stays in the block.
        let body = {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "refresh_token")
                .append_pair("client_id", device.client_id.as_str())
                .append_pair("refresh_token", refresh_token);
            Zeroizing::new(form.finish())
        };
        self.post_token_form(
            Grant::Refresh,
            body,
            &device_type,
            None,
        )
        .await
    }

    /// Posts one `connect/token` form. `extra_header` is the `Auth-Email` header of the
    /// password grant; the other grants send none.
    async fn post_token_form(
        &self,
        grant: Grant,
        body: Zeroizing<String>,
        device_type: &str,
        extra_header: Option<(&str, &str)>,
    ) -> Result<TokenResponse> {
        let url = self.env.identity.join("connect/token").map_err(url_err)?;
        // Do NOT add a `Bitwarden-Client-Name` header here or on any other request. The
        // server reads it to pick the Duo redirect: without it Duo returns to the web vault
        // (`client=web`, an https callback the user can copy), with it Duo switches to
        // `bitwarden://`, which this app must not use. See
        // docs/trials/2026-12-duo-webauthn-research.md.
        let mut req = self
            .http
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json")
            .header("Device-Type", device_type);
        if let Some((name, value)) = extra_header {
            req = req.header(name, value);
        }
        let resp = req.body((*body).clone()).send().await.map_err(net_err)?;
        let status = resp.status().as_u16();
        let text = Zeroizing::new(resp.text().await.map_err(net_err)?);
        if !(200..300).contains(&status) {
            return Err(map_error(status, &text, Some(grant)));
        }
        let raw: RawTokenResponse =
            serde_json::from_str(&text).map_err(|_| Error::Protocol("invalid token response"))?;
        TokenResponse::try_from(raw)
    }

    /// Asks the server to mail a login code for email two-factor.
    pub async fn send_email_login_code(
        &self,
        email: &str,
        password_hash: &str,
        device: &DeviceIdentity,
    ) -> Result<()> {
        let url = self
            .env
            .api
            .join("two-factor/send-email-login")
            .map_err(url_err)?;
        let body = serde_json::json!({
            "email": email,
            "masterPasswordHash": password_hash,
            "deviceIdentifier": device.id.to_string(),
        });
        let resp = self.post_json(url, &body).await?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(());
        }
        let text = resp.text().await.map_err(net_err)?;
        Err(map_error(status, &text, None))
    }

    /// Asks for an email two-factor code after SSO, with the `SsoEmail2faSessionToken` and
    /// `Email` of the challenge instead of a password hash.
    pub async fn send_email_login_code_sso(
        &self,
        email: &str,
        session_token: &str,
        device: &DeviceIdentity,
    ) -> Result<()> {
        let url = self
            .env
            .api
            .join("two-factor/send-email-login")
            .map_err(url_err)?;
        let body = serde_json::json!({
            "email": email,
            "ssoEmail2FaSessionToken": session_token,
            "deviceIdentifier": device.id.to_string(),
        });
        let resp = self.post_json(url, &body).await?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(());
        }
        let text = resp.text().await.map_err(net_err)?;
        Err(map_error(status, &text, None))
    }

    async fn post_json(&self, url: Url, body: &serde_json::Value) -> Result<reqwest::Response> {
        self.http.post(url).json(body).send().await.map_err(net_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ApiClient, Environment, Region};
    use crate::device::DeviceIdentity;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn parse(json: &str) -> Result<Kdf> {
        Kdf::try_from(serde_json::from_str::<PreloginResponse>(json).unwrap())
    }

    #[test]
    fn prelogin_parses_both_casings() {
        let a: PreloginResponse = serde_json::from_str(
            r#"{"kdf":1,"kdfIterations":3,"kdfMemory":64,"kdfParallelism":4}"#,
        )
        .unwrap();
        let b: PreloginResponse =
            serde_json::from_str(r#"{"Kdf":0,"KdfIterations":600000}"#).unwrap();
        assert_eq!(
            Kdf::try_from(a).unwrap(),
            Kdf::Argon2id {
                iterations: 3,
                memory_mib: 64,
                parallelism: 4
            }
        );
        assert_eq!(
            Kdf::try_from(b).unwrap(),
            Kdf::Pbkdf2 { iterations: 600000 }
        );
    }

    #[test]
    fn pbkdf2_limits() {
        assert!(parse(r#"{"kdf":0,"kdfIterations":5000}"#).is_ok());
        assert!(parse(r#"{"kdf":0,"kdfIterations":2000000}"#).is_ok());
        assert!(matches!(
            parse(r#"{"kdf":0,"kdfIterations":4999}"#),
            Err(Error::Crypto(_))
        ));
        assert!(matches!(
            parse(r#"{"kdf":0,"kdfIterations":2000001}"#),
            Err(Error::Crypto(_))
        ));
    }

    #[test]
    fn argon2_limits() {
        let ok = |i, m, p| {
            parse(&format!(
                r#"{{"kdf":1,"kdfIterations":{i},"kdfMemory":{m},"kdfParallelism":{p}}}"#
            ))
        };
        assert!(ok(3, 64, 4).is_ok());
        assert!(ok(2, 15, 1).is_ok());
        assert!(ok(10, 1024, 16).is_ok());
        // below minimum
        assert!(matches!(ok(1, 64, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 14, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 64, 0), Err(Error::Crypto(_))));
        // above maximum
        assert!(matches!(ok(11, 64, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 1025, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 64, 17), Err(Error::Crypto(_))));
    }

    #[test]
    fn argon2_missing_params_and_unknown_kind_rejected() {
        assert!(matches!(
            parse(r#"{"kdf":1,"kdfIterations":3}"#),
            Err(Error::Crypto(_))
        ));
        assert!(matches!(parse(r#"{"kdf":0}"#), Err(Error::Crypto(_))));
        assert!(matches!(
            parse(r#"{"kdf":7,"kdfIterations":600000}"#),
            Err(Error::Crypto(_))
        ));
    }

    async fn serve(
        responses: Vec<(&'static str, String)>,
    ) -> (Url, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let handle = tokio::spawn(async move {
            let mut paths = Vec::new();
            for (status, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    let n = sock.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if buf.len() >= h + 4 + len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&buf).to_string();
                paths.push(text.lines().next().unwrap().to_string());
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            paths
        });
        (base, handle)
    }

    #[tokio::test]
    async fn prelogin_falls_back_to_api_on_404() {
        let (base, handle) = serve(vec![
            ("404 Not Found", String::new()),
            ("200 OK", r#"{"kdf":0,"kdfIterations":600000}"#.to_string()),
        ])
        .await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let kdf = client.prelogin("a@b.c").await.unwrap();
        assert_eq!(kdf, Kdf::Pbkdf2 { iterations: 600000 });
        let paths = handle.await.unwrap();
        assert!(paths[0].starts_with("POST /identity/accounts/prelogin "));
        assert!(paths[1].starts_with("POST /api/accounts/prelogin "));
    }

    #[tokio::test]
    async fn prelogin_maps_server_errors() {
        let (base, _h) = serve(vec![("429 Too Many Requests", String::new())]).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        assert!(matches!(
            client.prelogin("a@b.c").await,
            Err(Error::RateLimited)
        ));
    }

    #[tokio::test]
    async fn credential_post_does_not_follow_redirect() {
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target.local_addr().unwrap();
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}", origin.local_addr().unwrap())
            .parse()
            .unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = origin.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target_addr}/identity/connect/token\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let r = client.login_password("a@b.c", "hash", &device, None).await;
        assert!(r.is_err(), "redirect must not turn into success");
        let hit =
            tokio::time::timeout(std::time::Duration::from_millis(500), target.accept()).await;
        assert!(hit.is_err(), "redirect target must never be contacted");
    }

    #[test]
    fn token_response_parses_vaultwarden_shape() {
        let raw: RawTokenResponse = serde_json::from_str(
            r#"{"access_token":"a","refresh_token":"r","expires_in":3600,"token_type":"Bearer",
                "Key":"2.AAAAAAAAAAAAAAAAAAAAAA==|AAAAAAAAAAAAAAAAAAAAAA==|AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                "PrivateKey":null,"TwoFactorToken":"t",
                "Kdf":0,"KdfIterations":600000,"KdfMemory":null,"KdfParallelism":null}"#,
        )
        .unwrap();
        let t = TokenResponse::try_from(raw).unwrap();
        assert_eq!(t.expires_in, 3600);
        assert!(t.key.is_some() && t.private_key.is_none());
        assert_eq!(t.kdf, Some(Kdf::Pbkdf2 { iterations: 600000 }));
        assert_eq!(
            t.two_factor_remember_token.as_deref().map(String::as_str),
            Some("t")
        );
        assert_eq!(format!("{t:?}"), "TokenResponse(..)");
    }

    #[test]
    fn token_response_with_cose_key_reports_unsupported_type() {
        let raw: RawTokenResponse =
            serde_json::from_str(r#"{"access_token":"a","Key":"7.AAAA"}"#).unwrap();
        let e = TokenResponse::try_from(raw).unwrap_err();
        assert!(matches!(e, Error::UnsupportedEncType(7)), "{e:?}");
        let raw: RawTokenResponse =
            serde_json::from_str(r#"{"access_token":"a","PrivateKey":"7.AAAA"}"#).unwrap();
        assert!(TokenResponse::try_from(raw).unwrap().private_key.is_none());
    }

    /// One-shot listener. Returns the raw request (head and body) it received.
    async fn capture(
        status: &'static str,
        body: &'static str,
    ) -> (Url, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let handle = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(h) = text.find("\r\n\r\n") {
                    let len = text[..h]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if buf.len() >= h + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (base, handle)
    }

    fn header_of(req: &str, name: &str) -> Option<String> {
        req.split("\r\n\r\n").next().unwrap().lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }

    fn form_of(req: &str) -> Vec<(String, String)> {
        let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
        url::form_urlencoded::parse(body.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    fn get<'a>(form: &'a [(String, String)], key: &str) -> Option<&'a str> {
        form.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    const TOKEN_OK: &str = r#"{"access_token":"a","refresh_token":"r","expires_in":60}"#;

    #[tokio::test]
    async fn login_password_sends_base_fields_and_headers() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Desktop);
        client
            .login_password("User+x@Example.test", "fake/hash+=", &device, None)
            .await
            .unwrap();
        let req = h.await.unwrap();
        assert!(req.starts_with("POST /identity/connect/token "));
        assert_eq!(
            header_of(&req, "content-type").as_deref(),
            Some("application/x-www-form-urlencoded")
        );
        assert_eq!(
            header_of(&req, "auth-email").as_deref(),
            Some(URL_SAFE_NO_PAD.encode("User+x@Example.test").as_str())
        );
        assert!(!header_of(&req, "auth-email").unwrap().contains('='));
        assert_eq!(header_of(&req, "device-type").as_deref(), Some("7"));
        assert_eq!(
            header_of(&req, "bitwarden-client-version").as_deref(),
            Some(crate::api::client::CLIENT_VERSION)
        );
        assert!(
            header_of(&req, "bitwarden-client-name").is_none(),
            "Bitwarden-Client-Name must never be sent (Duo client=web)"
        );
        let f = form_of(&req);
        assert_eq!(get(&f, "grant_type"), Some("password"));
        assert_eq!(get(&f, "username"), Some("User+x@Example.test"));
        assert_eq!(get(&f, "password"), Some("fake/hash+="));
        assert_eq!(get(&f, "scope"), Some("api offline_access"));
        assert_eq!(get(&f, "client_id"), Some("desktop"));
        assert_eq!(get(&f, "deviceType"), Some("7"));
        assert_eq!(
            get(&f, "deviceIdentifier"),
            Some(device.id.to_string().as_str())
        );
        assert_eq!(get(&f, "deviceName"), Some("QuickVault"));
        for absent in [
            "twoFactorToken",
            "twoFactorProvider",
            "twoFactorRemember",
            "newDeviceOtp",
        ] {
            assert!(get(&f, absent).is_none(), "{absent} must be absent");
        }
    }

    #[tokio::test]
    async fn login_password_sends_two_factor_fields() {
        for (remember, expected) in [(true, "1"), (false, "0")] {
            let (base, h) = capture("200 OK", TOKEN_OK).await;
            let client =
                ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
            let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
            let second = SecondFactor::TwoFactor {
                provider: TwoFactorProvider::Email,
                token: Zeroizing::new("123 456".to_string()),
                remember,
            };
            client
                .login_password("a@b.c", "fake-hash", &device, Some(&second))
                .await
                .unwrap();
            let f = form_of(&h.await.unwrap());
            assert_eq!(get(&f, "twoFactorToken"), Some("123 456"));
            assert_eq!(get(&f, "twoFactorProvider"), Some("1"));
            assert_eq!(get(&f, "twoFactorRemember"), Some(expected));
            assert!(get(&f, "newDeviceOtp").is_none());
        }
    }

    #[tokio::test]
    async fn login_password_sends_new_device_otp() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let second = SecondFactor::NewDeviceOtp(Zeroizing::new("654321".to_string()));
        client
            .login_password("a@b.c", "fake-hash", &device, Some(&second))
            .await
            .unwrap();
        let f = form_of(&h.await.unwrap());
        assert_eq!(get(&f, "newDeviceOtp"), Some("654321"));
        assert_eq!(get(&f, "grant_type"), Some("password"));
        assert!(get(&f, "twoFactorToken").is_none());
        assert!(get(&f, "twoFactorProvider").is_none());
    }

    #[tokio::test]
    async fn login_api_key_sends_client_credentials_form() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Desktop);
        client
            .login_api_key("user.0000-fake", "fake/secret+=", &device)
            .await
            .unwrap();
        let req = h.await.unwrap();
        assert!(req.starts_with("POST /identity/connect/token "));
        assert_eq!(
            header_of(&req, "content-type").as_deref(),
            Some("application/x-www-form-urlencoded")
        );
        assert_eq!(header_of(&req, "device-type").as_deref(), Some("7"));
        let f = form_of(&req);
        assert_eq!(get(&f, "grant_type"), Some("client_credentials"));
        assert_eq!(get(&f, "client_id"), Some("user.0000-fake"));
        assert_eq!(get(&f, "client_secret"), Some("fake/secret+="));
        assert_eq!(get(&f, "scope"), Some("api"));
        assert_eq!(get(&f, "deviceType"), Some("7"));
        assert_eq!(
            get(&f, "deviceIdentifier"),
            Some(device.id.to_string().as_str())
        );
        assert_eq!(get(&f, "deviceName"), Some("QuickVault"));
        for absent in ["username", "password", "refresh_token"] {
            assert!(get(&f, absent).is_none(), "{absent} must be absent");
        }
    }

    #[tokio::test]
    async fn login_api_key_maps_invalid_credentials() {
        let (base, _h) = capture(
            "400 Bad Request",
            r#"{"error":"invalid_client","error_description":"Invalid client_secret"}"#,
        )
        .await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let r = client.login_api_key("user.x", "fake", &device).await;
        assert!(matches!(r, Err(Error::InvalidCredentials)), "{r:?}");
    }

    #[tokio::test]
    async fn login_api_key_maps_vaultwarden_rejections() {
        for message in ["Invalid client_id", "Incorrect client_secret"] {
            let body = format!(
                r#"{{"message":"{message}","errorModel":{{"message":"{message}","object":"error"}},"error":"","error_description":""}}"#
            );
            let (base, _h) = capture("400 Bad Request", Box::leak(body.into_boxed_str())).await;
            let client =
                ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
            let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
            let r = client.login_api_key("user.x", "fake", &device).await;
            assert!(matches!(r, Err(Error::InvalidCredentials)), "{r:?}");
        }
    }

    #[tokio::test]
    async fn sso_code_and_refresh_invalid_grant_are_not_invalid_credentials() {
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let (base, _h) = capture("400 Bad Request", r#"{"error":"invalid_grant"}"#).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let r = client.login_sso_code("c", "v", 8065, &device).await;
        assert!(matches!(r, Err(Error::Server { status: 400, .. })), "{r:?}");
        let (base, _h) = capture("400 Bad Request", r#"{"error":"invalid_grant"}"#).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let r = client.refresh("fake-refresh", &device).await;
        assert!(matches!(r, Err(Error::Server { status: 400, .. })), "{r:?}");
        let (base, _h) = capture(
            "400 Bad Request",
            r#"{"error":"invalid_grant","ErrorModel":{"Message":"Username or password is incorrect. Try again."}}"#,
        )
        .await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let r = client.login_password("a@b.c", "h", &device, None).await;
        assert!(matches!(r, Err(Error::InvalidCredentials)), "{r:?}");
    }

    #[tokio::test]
    async fn refresh_with_invalid_token_is_server_error_with_message() {
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let (base, _h) = capture(
            "400 Bad Request",
            r#"{"error":"invalid_grant","error_description":"Invalid refresh token"}"#,
        )
        .await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        match client.refresh("stale", &device).await {
            Err(Error::Server {
                status: 400,
                message,
            }) => {
                assert_eq!(message, "Invalid refresh token")
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn refresh_sends_refresh_token_form() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Desktop);
        let t = client.refresh("fake-refresh+/=", &device).await.unwrap();
        assert_eq!(&**t.access_token, "a");
        let req = h.await.unwrap();
        assert!(req.starts_with("POST /identity/connect/token "));
        assert_eq!(
            header_of(&req, "content-type").as_deref(),
            Some("application/x-www-form-urlencoded")
        );
        let f = form_of(&req);
        assert_eq!(get(&f, "grant_type"), Some("refresh_token"));
        assert_eq!(get(&f, "client_id"), Some("desktop"));
        assert_eq!(get(&f, "refresh_token"), Some("fake-refresh+/="));
        for absent in ["username", "password", "client_secret", "scope"] {
            assert!(get(&f, absent).is_none(), "{absent} must be absent");
        }
    }

    #[tokio::test]
    async fn send_email_login_code_posts_json_to_api() {
        let (base, h) = capture("200 OK", "").await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        client
            .send_email_login_code("a@b.c", "fake-hash", &device)
            .await
            .unwrap();
        let req = h.await.unwrap();
        assert!(req.starts_with("POST /api/two-factor/send-email-login "));
        assert_eq!(
            header_of(&req, "bitwarden-client-version").as_deref(),
            Some(crate::api::client::CLIENT_VERSION)
        );
        assert!(header_of(&req, "content-type")
            .unwrap()
            .starts_with("application/json"));
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "email": "a@b.c",
                "masterPasswordHash": "fake-hash",
                "deviceIdentifier": device.id.to_string(),
            })
        );
    }

    #[tokio::test]
    async fn send_email_login_code_maps_errors() {
        let (base, _h) = capture("429 Too Many Requests", "").await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        assert!(matches!(
            client.send_email_login_code("a@b.c", "h", &device).await,
            Err(Error::RateLimited)
        ));
    }

    #[tokio::test]
    async fn login_password_sends_combined_second_factor() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let second = SecondFactor::Combined {
            provider: TwoFactorProvider::Authenticator,
            token: Zeroizing::new("111222".to_string()),
            remember: false,
            new_device_otp: Zeroizing::new("654321".to_string()),
        };
        client
            .login_password("a@b.c", "fake-hash", &device, Some(&second))
            .await
            .unwrap();
        let f = form_of(&h.await.unwrap());
        assert_eq!(get(&f, "twoFactorToken"), Some("111222"));
        assert_eq!(get(&f, "twoFactorProvider"), Some("0"));
        assert_eq!(get(&f, "twoFactorRemember"), Some("0"));
        assert_eq!(get(&f, "newDeviceOtp"), Some("654321"));
        assert!(!format!("{second:?}").contains("111222"));
        assert!(!format!("{second:?}").contains("654321"));
    }

    #[tokio::test]
    async fn login_sso_code_sends_authorization_code_form() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Desktop);
        client
            .login_sso_code("fake-code+/=", "fake-verifier", 8067, &device)
            .await
            .unwrap();
        let req = h.await.unwrap();
        assert!(req.starts_with("POST /identity/connect/token "));
        assert_eq!(
            header_of(&req, "content-type").as_deref(),
            Some("application/x-www-form-urlencoded")
        );
        assert_eq!(header_of(&req, "device-type").as_deref(), Some("7"));
        let f = form_of(&req);
        assert_eq!(get(&f, "grant_type"), Some("authorization_code"));
        assert_eq!(get(&f, "code"), Some("fake-code+/="));
        assert_eq!(get(&f, "code_verifier"), Some("fake-verifier"));
        assert_eq!(get(&f, "redirect_uri"), Some("http://localhost:8067"));
        assert_eq!(get(&f, "scope"), Some("api offline_access"));
        assert_eq!(get(&f, "client_id"), Some("desktop"));
        assert_eq!(get(&f, "deviceType"), Some("7"));
        assert_eq!(
            get(&f, "deviceIdentifier"),
            Some(device.id.to_string().as_str())
        );
        assert_eq!(get(&f, "deviceName"), Some("QuickVault"));
        for absent in ["username", "password", "twoFactorToken", "newDeviceOtp"] {
            assert!(get(&f, absent).is_none(), "{absent} must be absent");
        }
    }

    #[tokio::test]
    async fn login_sso_code_with_second_factor() {
        let (base, h) = capture("200 OK", TOKEN_OK).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        let second = SecondFactor::TwoFactor {
            provider: TwoFactorProvider::Duo,
            token: Zeroizing::new("code|state".to_string()),
            remember: false,
        };
        client
            .login_sso_code_with("c", "v", 8065, &device, Some(&second))
            .await
            .unwrap();
        let f = form_of(&h.await.unwrap());
        assert_eq!(get(&f, "grant_type"), Some("authorization_code"));
        assert_eq!(get(&f, "client_id"), Some("cli"));
        assert_eq!(get(&f, "twoFactorToken"), Some("code|state"));
        assert_eq!(get(&f, "twoFactorProvider"), Some("2"));
    }

    #[test]
    fn challenge_reads_sso_email_session_token() {
        let body = serde_json::json!({
            "TwoFactorProviders2": {"1": {"Email": "a***@b.c"}, "0": null},
            "SsoEmail2faSessionToken": "fake-session",
            "Email": "a@b.c"
        });
        let c = TwoFactorChallenge::from_body(&body).unwrap();
        assert_eq!(
            c.providers,
            vec![TwoFactorProvider::Authenticator, TwoFactorProvider::Email]
        );
        assert_eq!(
            c.sso_email_session_token.as_deref().map(String::as_str),
            Some("fake-session")
        );
        assert_eq!(c.email.as_deref(), Some("a@b.c"));
        let shown = format!("{c:?}");
        assert!(!shown.contains("fake-session") && !shown.contains("a@b.c"));
        let plain =
            TwoFactorChallenge::from_body(&serde_json::json!({"TwoFactorProviders2": {"0": null}}))
                .unwrap();
        assert!(plain.sso_email_session_token.is_none() && plain.email.is_none());
    }

    #[tokio::test]
    async fn send_email_login_code_sso_posts_session_token() {
        let (base, h) = capture("200 OK", "").await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)).unwrap());
        let device = DeviceIdentity::new_random(crate::device::ClientId::Cli);
        client
            .send_email_login_code_sso("a@b.c", "fake-session", &device)
            .await
            .unwrap();
        let req = h.await.unwrap();
        assert!(req.starts_with("POST /api/two-factor/send-email-login "));
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "email": "a@b.c",
                "ssoEmail2FaSessionToken": "fake-session",
                "deviceIdentifier": device.id.to_string(),
            })
        );
    }
}
