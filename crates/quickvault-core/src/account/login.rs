//! The login flow as a step machine: email and password, personal API key, or SSO, then
//! the second factors the server asks for. It reads no input. Each call returns the next
//! [`LoginStep`], and the caller (the app, or `qv-probe`) asks the user for it.
//!
//! The server is only read: the flow sends login requests, a sync and (on request) the
//! email two-factor code. It never changes the account.

use std::time::Duration;

use base64::Engine;
use url::Url;
use zeroize::Zeroizing;

use super::Account;
use crate::api::identity::{SecondFactor, TokenResponse, TwoFactorChallenge, TwoFactorProvider};
use crate::api::sso::{new_state, sso_url, Pkce, SsoListener, SSO_PORTS};
use crate::api::{ApiClient, Environment, Region};
use crate::crypto::{derive_master_key_async, EncString, Kdf, MasterKey};
use crate::device::DeviceIdentity;
use crate::store::AccountStore;
use crate::{Error, Result};

/// How long [`LoginFlow::wait_sso`] waits for the browser to come back (Plan 1 value).
pub const SSO_TIMEOUT: Duration = Duration::from_secs(300);
/// Login requests per login, counting the first one.
pub const MAX_SECOND_FACTOR_ROUNDS: usize = 4;

/// A call that does not fit the current step (for example a code before the login began).
const WRONG_STEP: Error = Error::Protocol("unexpected login step");

/// What the caller must ask the user for next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginStep {
    /// A second factor. `providers` holds only the supported ones, in server order.
    ///
    /// `email_sent_by_server`: Email is the only provider, and then the server mails a
    /// code together with the challenge (Bitwarden and Vaultwarden). Do not call
    /// [`LoginFlow::send_email_code`] before the first prompt: a second code would make
    /// the first one useless. Later prompts may offer a resend. When it is false and the
    /// user picks Email, call `send_email_code` first.
    ///
    /// `self_hosted_webauthn`: WebAuthn is offered on a self-hosted server. Then the
    /// security-key result passes through bitwarden.com in the browser (the connector's
    /// `https` callback host falls back to bitwarden.com), so ask the user's consent first.
    NeedsTwoFactor {
        providers: Vec<TwoFactorProvider>,
        email_sent_by_server: bool,
        self_hosted_webauthn: bool,
    },
    /// The emailed new-device verification code.
    NeedsNewDeviceCode,
    /// The master password, to decrypt (API key and SSO logins).
    NeedsMasterPassword,
    /// Logged in: call [`LoginFlow::finish`] or [`LoginFlow::into_done`].
    Done,
}

/// The result of a finished login: what a new account or a resumed session needs.
/// `device_id`, `client_id` and `region` name the device and the server the login used: a
/// resumed session must use the account's own ones (`AccountManager::resume_session_with`).
/// `Debug` shows no field.
pub struct LoginDone {
    pub email: String,
    pub kdf: Kdf,
    pub master_key: MasterKey,
    pub token: TokenResponse,
    pub device_id: uuid::Uuid,
    pub client_id: crate::device::ClientId,
    pub region: Region,
}

impl std::fmt::Debug for LoginDone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoginDone(..)")
    }
}

/// The first login request; the second-factor rounds repeat it.
enum Grant {
    Password {
        email: String,
        hash: Zeroizing<String>,
    },
    Sso {
        code: Zeroizing<String>,
        verifier: Zeroizing<String>,
        port: u16,
    },
}

/// A bound SSO callback listener and what its callback is checked against.
struct SsoPending {
    listener: SsoListener,
    state: String,
    verifier: Zeroizing<String>,
}

/// One login. Start it with `start_password`, `start_api_key` or `start_sso` (a start
/// call begins a new login and drops the state of an earlier one), answer the steps,
/// then `finish` (a new account) or `into_done` (for example a resumed session).
///
/// A failed call leaves the step as it was, so the caller can ask again. `Debug` shows
/// only the step.
pub struct LoginFlow {
    api: ApiClient,
    region: Region,
    device: DeviceIdentity,
    step: Option<LoginStep>,
    grant: Option<Grant>,
    sso: Option<SsoPending>,
    challenge: Option<TwoFactorChallenge>,
    two_factor: Option<(TwoFactorProvider, Zeroizing<String>)>,
    new_device_otp: Option<Zeroizing<String>>,
    rounds: usize,
    email: Option<String>,
    kdf: Option<Kdf>,
    token: Option<TokenResponse>,
    /// The user key wrapped with the master key, for the password check of
    /// `submit_master_password`.
    protected_user_key: Option<EncString>,
    master_key: Option<MasterKey>,
}

impl std::fmt::Debug for LoginFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginFlow")
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

impl LoginFlow {
    /// A flow for `region` with this device identity (keep it stable:
    /// `store::load_or_create_device`). An unsafe server URL is `InsecureServerUrl`.
    pub fn new(region: Region, device: DeviceIdentity) -> Result<LoginFlow> {
        let env = Environment::from_region(&region)?;
        Ok(LoginFlow {
            api: ApiClient::new(env),
            region,
            device,
            step: None,
            grant: None,
            sso: None,
            challenge: None,
            two_factor: None,
            new_device_otp: None,
            rounds: 0,
            email: None,
            kdf: None,
            token: None,
            protected_user_key: None,
            master_key: None,
        })
    }

    /// The step the last call returned. `None` before a start and after the round cap
    /// error ("too many second-factor rounds"): that error ends the login, so there is no
    /// step to answer and only a new start call goes on. (`finish` and `into_done` take
    /// the flow, so a finished flow has no step either.)
    pub fn step(&self) -> Option<&LoginStep> {
        self.step.as_ref()
    }

    /// The server this flow logs in to.
    pub fn region(&self) -> &Region {
        &self.region
    }

    /// The device identity this flow presents to the server.
    pub fn device(&self) -> &DeviceIdentity {
        &self.device
    }

    /// Stops a pending SSO (after `start_sso`, before `wait_sso` got the callback): the
    /// callback listener is dropped, so its port is free again. The step stays as it was;
    /// a new `start_sso` starts over. Does nothing when no SSO is pending. (A `wait_sso`
    /// that is running owns the listener: drop that future to stop it.)
    pub fn cancel_sso(&mut self) {
        self.sso = None;
    }

    /// The port of the SSO callback listener while `wait_sso` is pending.
    pub fn sso_port(&self) -> Option<u16> {
        self.sso.as_ref().map(|s| s.listener.port())
    }

    /// True once `wait_sso` got the browser callback, also when the token request after
    /// it failed (the caller can tell a callback problem from a server one).
    pub fn sso_callback_received(&self) -> bool {
        matches!(self.grant, Some(Grant::Sso { .. }))
    }

    /// Ends the login after the round cap: no step, and the secrets of the login (the
    /// password hash, the codes, the master key) are dropped. `rounds` stays at the cap,
    /// so no request is sent until a new start call.
    fn end(&mut self) {
        let rounds = self.rounds;
        self.reset();
        self.rounds = rounds;
    }

    fn reset(&mut self) {
        self.step = None;
        self.grant = None;
        self.sso = None;
        self.challenge = None;
        self.two_factor = None;
        self.new_device_otp = None;
        self.rounds = 0;
        self.email = None;
        self.kdf = None;
        self.token = None;
        self.protected_user_key = None;
        self.master_key = None;
    }

    /// Email and master password: prelogin (KDF), the KDF, then the password grant.
    pub async fn start_password(
        &mut self,
        email: &str,
        password: Zeroizing<String>,
    ) -> Result<LoginStep> {
        self.reset();
        let kdf = self.api.prelogin(email).await?;
        let master_key =
            derive_master_key_async(password.clone(), email.to_string(), kdf.clone()).await?;
        let hash = master_key.password_hash(&password);
        drop(password);
        self.email = Some(email.to_string());
        self.kdf = Some(kdf);
        self.master_key = Some(master_key);
        self.grant = Some(Grant::Password {
            email: email.to_string(),
            hash,
        });
        self.round().await
    }

    /// Personal API key (`client_id` is `user.<uuid>`). The next step is
    /// `NeedsMasterPassword`: the key logs in, but only the master password decrypts.
    pub async fn start_api_key(
        &mut self,
        client_id: &str,
        client_secret: Zeroizing<String>,
    ) -> Result<LoginStep> {
        self.reset();
        let token = self
            .api
            .login_api_key(client_id, &client_secret, &self.device)
            .await?;
        drop(client_secret);
        // The probe took the KDF from prelogin on this path; so does the flow.
        self.ask_master_password(token, false).await
    }

    /// Starts SSO: binds the callback listener (127.0.0.1 and [::1], ports 8065-8070) and
    /// returns the web vault address to open in the browser. Then call `wait_sso`.
    pub async fn start_sso(&mut self, identifier: &str, email: Option<&str>) -> Result<Url> {
        self.reset();
        let pkce = Pkce::new();
        let state = new_state();
        let listener = SsoListener::bind(SSO_PORTS).await?;
        let url = sso_url(
            self.api.environment(),
            self.device.client_id,
            listener.port(),
            &state,
            &pkce.challenge,
            email.unwrap_or(""),
            identifier,
        );
        self.sso = Some(SsoPending {
            listener,
            state,
            verifier: pkce.verifier,
        });
        Ok(url)
    }

    /// Waits up to [`SSO_TIMEOUT`] for the browser callback, then sends the code grant.
    pub async fn wait_sso(&mut self) -> Result<LoginStep> {
        let pending = self.sso.take().ok_or(WRONG_STEP)?;
        let (port, code) = pending.listener.wait(pending.state, SSO_TIMEOUT).await?;
        self.grant = Some(Grant::Sso {
            code: Zeroizing::new(code),
            verifier: pending.verifier,
            port,
        });
        self.round().await
    }

    /// Repeats the login with the second factor (and a new-device code given before).
    /// `provider` must be one of the step's providers.
    pub async fn submit_two_factor(
        &mut self,
        provider: TwoFactorProvider,
        token: Zeroizing<String>,
    ) -> Result<LoginStep> {
        match &self.step {
            Some(LoginStep::NeedsTwoFactor { providers, .. }) if providers.contains(&provider) => {}
            _ => return Err(WRONG_STEP),
        }
        self.two_factor = Some((provider, token));
        self.round().await
    }

    /// Asks the server to mail an email two-factor code (see `email_sent_by_server`).
    pub async fn send_email_code(&mut self) -> Result<()> {
        match &self.step {
            Some(LoginStep::NeedsTwoFactor { providers, .. })
                if providers.contains(&TwoFactorProvider::Email) => {}
            _ => return Err(WRONG_STEP),
        }
        let challenge = self.challenge.as_ref().ok_or(WRONG_STEP)?;
        match self.grant.as_ref().ok_or(WRONG_STEP)? {
            Grant::Password { email, hash } => {
                self.api
                    .send_email_login_code(email, hash, &self.device)
                    .await
            }
            Grant::Sso { .. } => match (&challenge.email, &challenge.sso_email_session_token) {
                (Some(email), Some(token)) => {
                    self.api
                        .send_email_login_code_sso(email, token, &self.device)
                        .await
                }
                _ => Err(Error::Protocol("no SSO email session token")),
            },
        }
    }

    /// The Duo page to open for `provider` (Duo or OrganizationDuo), checked like the web
    /// vault's `duo-redirect.ts`. Read the result with [`LoginFlow::parse_duo_result`].
    pub fn duo_url(&self, provider: TwoFactorProvider) -> Result<Url> {
        let challenge = self.challenge.as_ref().ok_or(WRONG_STEP)?;
        duo_auth_url(&challenge.raw, provider)
    }

    /// Duo returns the browser to `{vault}/duo-redirect-connector.html?client=..&code=..&state=..`.
    /// The server expects the token `code|state` (bitwarden/server
    /// DuoUniversalTokenService.cs, `ValidateDuoUniversalTokenAsync` splits on `|`).
    pub fn parse_duo_result(pasted: &str) -> Result<Zeroizing<String>> {
        const BAD: Error = Error::Protocol("invalid Duo result");
        let url: Url = pasted.trim().parse().map_err(|_| BAD)?;
        let mut code = None;
        let mut state = None;
        for (k, v) in url.query_pairs() {
            match &*k {
                "code" => code = Some(Zeroizing::new(v.into_owned())),
                "state" => state = Some(Zeroizing::new(v.into_owned())),
                _ => {}
            }
        }
        match (code, state) {
            (Some(c), Some(s)) if !c.is_empty() && !s.is_empty() && !c.contains('|') => {
                Ok(Zeroizing::new(format!("{}|{}", *c, *s)))
            }
            _ => Err(BAD),
        }
    }

    /// The web vault WebAuthn connector page for the current challenge (see
    /// `webauthn_connector_url`). Read the result with [`LoginFlow::parse_webauthn_result`].
    pub fn webauthn_url(&self) -> Result<Url> {
        let challenge = self.challenge.as_ref().ok_or(WRONG_STEP)?;
        webauthn_connector_url(self.api.environment(), &challenge.raw)
    }

    /// Reads the assertion JSON from the pasted callback address.
    pub fn parse_webauthn_result(pasted: &str) -> Result<Zeroizing<String>> {
        const BAD: Error = Error::Protocol("invalid WebAuthn result");
        let url: Url = pasted.trim().parse().map_err(|_| BAD)?;
        let mut data = None;
        for (k, v) in url.query_pairs() {
            match &*k {
                "error" => return Err(Error::Protocol("WebAuthn connector reported an error")),
                "data" => data = Some(Zeroizing::new(v.into_owned())),
                _ => {}
            }
        }
        let data = data.ok_or(BAD)?;
        let v: serde_json::Value = serde_json::from_str(&data).map_err(|_| BAD)?;
        if v.get("id").and_then(serde_json::Value::as_str).is_none()
            || !v.get("response").is_some_and(serde_json::Value::is_object)
        {
            return Err(BAD);
        }
        Ok(data)
    }

    /// Repeats the login with the new-device code (and a two-factor token given before).
    pub async fn submit_new_device_code(&mut self, code: Zeroizing<String>) -> Result<LoginStep> {
        if self.step != Some(LoginStep::NeedsNewDeviceCode) {
            return Err(WRONG_STEP);
        }
        self.new_device_otp = Some(code);
        self.round().await
    }

    /// API key and SSO logins: derives the master key and checks that it opens the user
    /// key. A wrong password is `InvalidCredentials`; the step stays.
    pub async fn submit_master_password(
        &mut self,
        password: Zeroizing<String>,
    ) -> Result<LoginStep> {
        if self.step != Some(LoginStep::NeedsMasterPassword) {
            return Err(WRONG_STEP);
        }
        let email = self.email.clone().ok_or(WRONG_STEP)?;
        let kdf = self.kdf.clone().ok_or(WRONG_STEP)?;
        let master_key = derive_master_key_async(password, email, kdf).await?;
        let protected = self.protected_user_key.as_ref().ok_or(WRONG_STEP)?;
        master_key
            .decrypt_user_key(protected)
            .map_err(|e| match e {
                Error::MacMismatch => Error::InvalidCredentials,
                other => other,
            })?;
        self.master_key = Some(master_key);
        self.step = Some(LoginStep::Done);
        Ok(LoginStep::Done)
    }

    /// The login result, only after `LoginStep::Done` (else `Protocol`).
    pub fn into_done(self) -> Result<LoginDone> {
        if self.step != Some(LoginStep::Done) {
            return Err(WRONG_STEP);
        }
        match (self.email, self.kdf, self.master_key, self.token) {
            (Some(email), Some(kdf), Some(master_key), Some(token)) => Ok(LoginDone {
                email,
                kdf,
                master_key,
                token,
                device_id: self.device.id,
                client_id: self.device.client_id,
                region: self.region,
            }),
            _ => Err(WRONG_STEP),
        }
    }

    /// Makes the new account (`Account::create_from_login`: sync, then the encrypted files
    /// in `store`). Only after `LoginStep::Done` (else `Protocol`). Add it to the manager
    /// with `AccountManager::add`.
    pub async fn finish(self, store: &AccountStore) -> Result<Account> {
        let api = self.api.clone();
        let region = self.region.clone();
        let device = self.device.clone();
        let done = self.into_done()?;
        Account::create_from_login(
            store,
            &api,
            region,
            &device,
            &done.email,
            done.kdf,
            &done.master_key,
            done.token,
        )
        .await
    }

    /// One login request with what the user gave so far, and the step it leads to.
    async fn round(&mut self) -> Result<LoginStep> {
        const TOO_MANY: Error = Error::Protocol("too many second-factor rounds");
        // Also after the limit error: a later submit call sends nothing.
        if self.rounds >= MAX_SECOND_FACTOR_ROUNDS {
            self.end();
            return Err(TOO_MANY);
        }
        let second = build_second(&self.two_factor, &self.new_device_otp);
        let result = match self.grant.as_ref().ok_or(WRONG_STEP)? {
            Grant::Password { email, hash } => {
                self.api
                    .login_password(email, hash, &self.device, second.as_ref())
                    .await
            }
            Grant::Sso {
                code,
                verifier,
                port,
            } => {
                self.api
                    .login_sso_code_with(code, verifier, *port, &self.device, second.as_ref())
                    .await
            }
        };
        drop(second);
        self.rounds += 1;
        let step = match result {
            Ok(token) => return self.after_token(token).await,
            Err(Error::TwoFactorRequired(challenge)) => {
                let providers = supported_providers(&challenge.providers)?;
                let step = LoginStep::NeedsTwoFactor {
                    email_sent_by_server: challenge.providers == [TwoFactorProvider::Email],
                    self_hosted_webauthn: providers.contains(&TwoFactorProvider::WebAuthn)
                        && is_self_hosted(self.api.environment()),
                    providers,
                };
                self.challenge = Some(challenge);
                step
            }
            Err(Error::NewDeviceVerificationRequired) => LoginStep::NeedsNewDeviceCode,
            Err(e) => return Err(e),
        };
        // No more requests are allowed: do not ask the user for a code that is never sent.
        if self.rounds >= MAX_SECOND_FACTOR_ROUNDS {
            self.end();
            return Err(TOO_MANY);
        }
        self.step = Some(step.clone());
        Ok(step)
    }

    /// The grant succeeded. A password login is done (the KDF of the token wins over the
    /// prelogin one). An SSO login still needs the master password.
    async fn after_token(&mut self, token: TokenResponse) -> Result<LoginStep> {
        match self.grant.as_ref().ok_or(WRONG_STEP)? {
            Grant::Password { .. } => {
                if let Some(kdf) = token.kdf.clone() {
                    self.kdf = Some(kdf);
                }
                self.token = Some(token);
                self.step = Some(LoginStep::Done);
                Ok(LoginStep::Done)
            }
            Grant::Sso { .. } => self.ask_master_password(token, true).await,
        }
    }

    /// Syncs once for the email and the wrapped user key, takes the KDF (from the token
    /// when `token_kdf` and it has one, else prelogin), and asks for the master password.
    /// An account without a master-password key (TDE, Key Connector) is
    /// `NoMasterPasswordKey` before any password is asked.
    async fn ask_master_password(
        &mut self,
        token: TokenResponse,
        token_kdf: bool,
    ) -> Result<LoginStep> {
        let sync = self.api.sync(&token.access_token).await?;
        let protected = match &token.key {
            Some(k) => k.clone(),
            None => sync.profile.protected_user_key()?.clone(),
        };
        let email = sync.profile.email.clone();
        drop(sync);
        let kdf = match token.kdf.clone().filter(|_| token_kdf) {
            Some(kdf) => kdf,
            None => self.api.prelogin(&email).await?,
        };
        self.email = Some(email);
        self.kdf = Some(kdf);
        self.protected_user_key = Some(protected);
        self.token = Some(token);
        self.step = Some(LoginStep::NeedsMasterPassword);
        Ok(LoginStep::NeedsMasterPassword)
    }
}

/// The offered providers the flow can handle, in server order. None of them is
/// `Protocol("unsupported two-factor provider")`.
fn supported_providers(providers: &[TwoFactorProvider]) -> Result<Vec<TwoFactorProvider>> {
    let supported: Vec<TwoFactorProvider> = providers
        .iter()
        .copied()
        .filter(|p| {
            matches!(
                p,
                TwoFactorProvider::Authenticator
                    | TwoFactorProvider::Email
                    | TwoFactorProvider::Duo
                    | TwoFactorProvider::OrganizationDuo
                    | TwoFactorProvider::WebAuthn
            )
        })
        .collect();
    if supported.is_empty() {
        return Err(Error::Protocol("unsupported two-factor provider"));
    }
    Ok(supported)
}

/// Combines what the user gave so far: a repeat request keeps the two-factor token when a
/// new-device code is asked for next, and the other way round.
fn build_second(
    two_factor: &Option<(TwoFactorProvider, Zeroizing<String>)>,
    otp: &Option<Zeroizing<String>>,
) -> Option<SecondFactor> {
    match (two_factor, otp) {
        (Some((provider, token)), Some(otp)) => Some(SecondFactor::Combined {
            provider: *provider,
            token: token.clone(),
            remember: false,
            new_device_otp: otp.clone(),
        }),
        (Some((provider, token)), None) => Some(SecondFactor::TwoFactor {
            provider: *provider,
            token: token.clone(),
            remember: false,
        }),
        (None, Some(otp)) => Some(SecondFactor::NewDeviceOtp(otp.clone())),
        (None, None) => None,
    }
}

/// The Duo `AuthUrl` of the challenge, checked like the web vault's
/// `duo-redirect.ts` (`redirectToDuoFrameless`): https, no credentials, no port,
/// host `api-<x>.duosecurity.com` or `api-<x>.duofederal.com`, path `/oauth/v1/authorize`.
fn duo_auth_url(raw: &serde_json::Value, provider: TwoFactorProvider) -> Result<Url> {
    const BAD: Error = Error::Protocol("invalid Duo data");
    let text = raw
        .get(provider.id().to_string())
        .and_then(|v| v.get("AuthUrl"))
        .and_then(serde_json::Value::as_str)
        .ok_or(BAD)?;
    let url: Url = text.parse().map_err(|_| BAD)?;
    let host = url.host_str().unwrap_or("");
    let label_ok = |rest: &str| {
        rest.strip_prefix("api-")
            .is_some_and(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    let host_ok = [".duosecurity.com", ".duofederal.com"]
        .iter()
        .any(|suffix| host.strip_suffix(suffix).is_some_and(label_ok));
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.path() != "/oauth/v1/authorize"
        || !host_ok
    {
        return Err(BAD);
    }
    Ok(url)
}

/// The web vault WebAuthn connector in its v2 form with `deeplinkScheme=https`: after the
/// key is read it navigates to `https://<appLinkHost>/webauthn-callback?data=<assertion>`
/// (bitwarden/clients apps/web/src/connectors/webauthn.ts and common.ts,
/// `buildMobileDeeplinkUriFromParam`). `appLinkHost` follows the vault host
/// (bitwarden.com, bitwarden.eu, ...), with bitwarden.com as the fallback for any other
/// host. No `bitwarden://` link is involved.
fn webauthn_connector_url(env: &Environment, raw: &serde_json::Value) -> Result<Url> {
    let provider = raw
        .get(TwoFactorProvider::WebAuthn.id().to_string())
        .filter(|v| v.is_object())
        .ok_or(Error::Protocol("invalid WebAuthn data"))?;
    let payload = serde_json::json!({
        "data": provider.to_string(),
        "headerText": "QuickVault",
        "btnText": "Read security key",
        "btnReturnText": "Continue",
    });
    let encoded = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
    let mut url = env
        .web_vault
        .join("webauthn-connector.html")
        .map_err(|_| Error::Protocol("invalid server URL"))?;
    url.query_pairs_mut()
        .append_pair("data", &encoded)
        .append_pair("deeplinkScheme", "https");
    Ok(url)
}

/// True unless `env` is the US or EU cloud.
fn is_self_hosted(env: &Environment) -> bool {
    [Region::Us, Region::Eu]
        .iter()
        .all(|r| Environment::from_region(r).ok().as_ref() != Some(env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::identity::SecondFactor;
    use crate::api::{Environment, Region};
    use crate::crypto::{derive_master_key, EncString, Kdf, SymmetricKey};
    use crate::device::{ClientId, DeviceIdentity};
    use crate::store::{load_or_create_device, AccountStore};
    use crate::Error;
    use url::Url;
    use zeroize::Zeroizing;

    fn z(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_string())
    }

    #[test]
    fn duo_auth_url_is_validated() {
        let raw =
            |u: &str| serde_json::json!({"2": {"Host": "api-x.duosecurity.com", "AuthUrl": u}});
        let ok = "https://api-1a2b.duosecurity.com/oauth/v1/authorize?response_type=code&request=x";
        assert_eq!(
            duo_auth_url(&raw(ok), TwoFactorProvider::Duo)
                .unwrap()
                .as_str(),
            ok
        );
        for bad in [
            "http://api-1a2b.duosecurity.com/oauth/v1/authorize",
            "https://evil.example/oauth/v1/authorize",
            "https://api-1a2b.duosecurity.com.evil.example/oauth/v1/authorize",
            "https://api-1a2b.duosecurity.com/other",
            "https://u:p@api-1a2b.duosecurity.com/oauth/v1/authorize",
            "https://api-1a2b.duosecurity.com:8443/oauth/v1/authorize",
        ] {
            assert!(
                duo_auth_url(&raw(bad), TwoFactorProvider::Duo).is_err(),
                "{bad}"
            );
        }
        // OrganizationDuo reads its own entry.
        assert!(duo_auth_url(&raw(ok), TwoFactorProvider::OrganizationDuo).is_err());
        let org = serde_json::json!({"6": {"AuthUrl": ok}});
        assert!(duo_auth_url(&org, TwoFactorProvider::OrganizationDuo).is_ok());
    }

    #[test]
    fn duo_result_from_pasted_address() {
        let t = LoginFlow::parse_duo_result(
            "https://vault.bitwarden.com/duo-redirect-connector.html?client=web&code=C0de%2B&state=St.1",
        )
        .unwrap();
        assert_eq!(t.as_str(), "C0de+|St.1");
        assert_eq!(
            LoginFlow::parse_duo_result("  https://x/y?state=s&code=c \n")
                .unwrap()
                .as_str(),
            "c|s"
        );
        assert!(matches!(
            LoginFlow::parse_duo_result("https://x/y?code=c"),
            Err(Error::Protocol("invalid Duo result"))
        ));
        assert!(matches!(
            LoginFlow::parse_duo_result("not a url"),
            Err(Error::Protocol("invalid Duo result"))
        ));
    }

    #[test]
    fn webauthn_connector_url_carries_challenge() {
        use base64::Engine;
        let env = Environment::from_region(&Region::Us).unwrap();
        let provider = serde_json::json!({"challenge": "Y2g", "allowCredentials": [], "rpId": "bitwarden.com"});
        let raw = serde_json::json!({"7": provider});
        let url = webauthn_connector_url(&env, &raw).unwrap();
        assert_eq!(
            url.origin().ascii_serialization(),
            "https://vault.bitwarden.com"
        );
        assert_eq!(url.path(), "/webauthn-connector.html");
        let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(q.get("deeplinkScheme").map(String::as_str), Some("https"));
        assert!(!q.contains_key("parent") && !q.contains_key("v"));
        // `+` must be percent-encoded: the connector turns a literal `+` into a space.
        assert!(!url.query().unwrap().contains('+'));
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(q["data"].as_bytes())
            .unwrap();
        let obj: serde_json::Value = serde_json::from_slice(&decoded).unwrap();
        let inner: serde_json::Value = serde_json::from_str(obj["data"].as_str().unwrap()).unwrap();
        assert_eq!(inner, provider);
        for key in ["headerText", "btnText", "btnReturnText"] {
            assert!(obj[key]
                .as_str()
                .is_some_and(|s| !s.is_empty() && !s.contains('%')));
        }
        assert!(obj.get("mobile").is_none() && obj.get("callbackUri").is_none());
        assert!(webauthn_connector_url(&env, &serde_json::json!({"0": null})).is_err());
        assert!(!url.as_str().contains("bitwarden://"));
    }

    #[test]
    fn webauthn_result_from_pasted_address() {
        let data = r#"{"id":"abc","rawId":"abc","type":"public-key","extensions":{},"response":{"authenticatorData":"a","clientDataJson":"b","signature":"c"}}"#;
        let mut u: Url = "https://bitwarden.com/webauthn-callback".parse().unwrap();
        u.query_pairs_mut().append_pair("data", data);
        assert_eq!(
            LoginFlow::parse_webauthn_result(u.as_str())
                .unwrap()
                .as_str(),
            data
        );
        assert!(matches!(
            LoginFlow::parse_webauthn_result(
                "https://bitwarden.com/webauthn-callback?error=No%20data."
            ),
            Err(Error::Protocol("WebAuthn connector reported an error"))
        ));
        assert!(matches!(
            LoginFlow::parse_webauthn_result("https://bitwarden.com/webauthn-callback?data=%7B%7D"),
            Err(Error::Protocol("invalid WebAuthn result"))
        ));
        assert!(matches!(
            LoginFlow::parse_webauthn_result("nonsense"),
            Err(Error::Protocol("invalid WebAuthn result"))
        ));
    }

    #[test]
    fn second_factor_keeps_both_parts() {
        use TwoFactorProvider::*;
        let tf = Some((Authenticator, Zeroizing::new("111".to_string())));
        let otp = Some(Zeroizing::new("222".to_string()));
        assert!(build_second(&None, &None).is_none());
        assert!(matches!(
            build_second(&tf, &None),
            Some(SecondFactor::TwoFactor { token, .. }) if *token == "111"
        ));
        assert!(matches!(
            build_second(&None, &otp),
            Some(SecondFactor::NewDeviceOtp(o)) if *o == "222"
        ));
        assert!(matches!(
            build_second(&tf, &otp),
            Some(SecondFactor::Combined { token, new_device_otp, provider: Authenticator, .. })
                if *token == "111" && *new_device_otp == "222"
        ));
    }

    #[test]
    fn self_hosted_is_neither_cloud() {
        let us = Environment::from_region(&Region::Us).unwrap();
        let eu = Environment::from_region(&Region::Eu).unwrap();
        let own = Environment::from_region(&Region::SelfHosted(
            "https://vw.example.test".parse().unwrap(),
        ))
        .unwrap();
        assert!(!is_self_hosted(&us) && !is_self_hosted(&eu) && is_self_hosted(&own));
    }

    // ---- the flow against a scripted local server ----

    async fn fake_identity(
        responses: Vec<(&'static str, String)>,
    ) -> (Url, tokio::task::JoinHandle<Vec<String>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let handle = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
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
                            requests.push(text);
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
            }
            requests
        });
        (base, handle)
    }

    /// The body of a recorded request.
    fn body(request: &str) -> &str {
        &request[request.find("\r\n\r\n").unwrap() + 4..]
    }

    fn form(request: &str) -> std::collections::HashMap<String, String> {
        url::form_urlencoded::parse(body(request).as_bytes())
            .into_owned()
            .collect()
    }

    const PRELOGIN: &str = r#"{"kdf":0,"kdfIterations":5000}"#;
    const TWO_FACTOR: &str = r#"{"error":"invalid_grant","error_description":"Two factor required.","TwoFactorProviders2":{"0":null}}"#;
    const NEW_DEVICE: &str =
        r#"{"error":"invalid_grant","error_description":"New device verification required."}"#;
    const TOKEN: &str = r#"{"access_token":"a","refresh_token":"r","expires_in":60}"#;
    const EMAIL_ONLY: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"1":{"Email":"a***@b.c"}}}"#;
    const EMAIL_OR_TOTP: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"0":null,"1":{"Email":"a***@b.c"}}}"#;
    const UNSUPPORTED: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"3":null,"5":null}}"#;
    const WEBAUTHN: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"0":null,"7":{"challenge":"Y2g"}}}"#;

    fn flow_at(base: Url) -> LoginFlow {
        LoginFlow::new(
            Region::SelfHosted(base),
            DeviceIdentity::new_random(ClientId::Cli),
        )
        .unwrap()
    }

    fn kdf() -> Kdf {
        Kdf::Pbkdf2 { iterations: 5000 }
    }

    /// The sync JSON of a user whose user key opens with `password`.
    fn sync_json(email: &str, password: &str) -> String {
        let mk = derive_master_key(password, email, &kdf()).unwrap();
        let protected = EncString::encrypt(&SymmetricKey::generate().to_bytes(), &mk.stretch());
        serde_json::json!({
            "profile": { "id": uuid::Uuid::from_u128(7), "email": email,
                         "key": protected.to_string(), "organizations": [] },
            "ciphers": [], "folders": [], "collections": [], "policies": [],
        })
        .to_string()
    }

    #[tokio::test]
    async fn two_factor_then_new_device_sends_both() {
        let (base, h) = fake_identity(vec![
            ("200 OK", PRELOGIN.into()),
            ("400 Bad Request", TWO_FACTOR.into()),
            ("400 Bad Request", NEW_DEVICE.into()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let mut flow = flow_at(base.clone());
        let device_id = flow.device().id;
        assert_eq!(flow.region(), &Region::SelfHosted(base.clone()));
        let step = flow.start_password("a@b.c", z("pw")).await.unwrap();
        assert_eq!(
            step,
            LoginStep::NeedsTwoFactor {
                providers: vec![TwoFactorProvider::Authenticator],
                email_sent_by_server: false,
                self_hosted_webauthn: false,
            }
        );
        let step = flow
            .submit_two_factor(TwoFactorProvider::Authenticator, z("123456"))
            .await
            .unwrap();
        assert_eq!(step, LoginStep::NeedsNewDeviceCode);
        let step = flow.submit_new_device_code(z("999888")).await.unwrap();
        assert_eq!(step, LoginStep::Done);
        let requests = h.await.unwrap();
        assert_eq!(requests.len(), 4);
        let last = form(&requests[3]);
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("twoFactorProvider").map(String::as_str), Some("0"));
        assert_eq!(last.get("newDeviceOtp").map(String::as_str), Some("999888"));
        for r in &requests {
            assert!(!r.to_lowercase().contains("bitwarden-client-name"));
        }
        let done = flow.into_done().unwrap();
        assert_eq!(done.email, "a@b.c");
        assert_eq!(done.kdf, kdf());
        assert_eq!(&*done.token.access_token, "a");
        // The result names the device and the server it logged in with.
        assert_eq!(done.device_id, device_id);
        assert_eq!(done.client_id, ClientId::Cli);
        assert_eq!(done.region, Region::SelfHosted(base));
    }

    #[tokio::test]
    async fn new_device_otp_is_kept_for_two_factor_round() {
        // An SSO grant: the token asks for the master password after a sync.
        let (base, h) = fake_identity(vec![
            ("400 Bad Request", NEW_DEVICE.into()),
            ("400 Bad Request", TWO_FACTOR.into()),
            ("200 OK", TOKEN.into()),
            ("200 OK", sync_json("s@b.c", "pw")),
            ("200 OK", PRELOGIN.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        flow.grant = Some(Grant::Sso {
            code: z("c"),
            verifier: z("v"),
            port: 8065,
        });
        assert_eq!(flow.round().await.unwrap(), LoginStep::NeedsNewDeviceCode);
        assert!(matches!(
            flow.submit_new_device_code(z("999888")).await.unwrap(),
            LoginStep::NeedsTwoFactor { .. }
        ));
        let step = flow
            .submit_two_factor(TwoFactorProvider::Authenticator, z("123456"))
            .await
            .unwrap();
        assert_eq!(step, LoginStep::NeedsMasterPassword);
        let requests = h.await.unwrap();
        let last = form(&requests[2]);
        assert_eq!(
            last.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("newDeviceOtp").map(String::as_str), Some("999888"));
        assert!(requests[4].contains("prelogin"));
    }

    #[tokio::test]
    async fn email_only_challenge_reports_server_sent() {
        let (base, h) = fake_identity(vec![
            ("200 OK", PRELOGIN.into()),
            ("400 Bad Request", EMAIL_ONLY.into()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        let step = flow.start_password("a@b.c", z("pw")).await.unwrap();
        assert_eq!(
            step,
            LoginStep::NeedsTwoFactor {
                providers: vec![TwoFactorProvider::Email],
                email_sent_by_server: true,
                self_hosted_webauthn: false,
            }
        );
        let step = flow
            .submit_two_factor(TwoFactorProvider::Email, z("123456"))
            .await
            .unwrap();
        assert_eq!(step, LoginStep::Done);
        // No request for a second code.
        let requests = h.await.unwrap();
        assert_eq!(requests.len(), 3);
        let last = form(&requests[2]);
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("twoFactorProvider").map(String::as_str), Some("1"));
    }

    #[tokio::test]
    async fn email_among_several_is_sent_on_request() {
        let (base, h) = fake_identity(vec![
            ("200 OK", PRELOGIN.into()),
            ("400 Bad Request", EMAIL_OR_TOTP.into()),
            ("200 OK", String::new()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        let step = flow.start_password("a@b.c", z("pw")).await.unwrap();
        assert!(matches!(
            step,
            LoginStep::NeedsTwoFactor {
                email_sent_by_server: false,
                ..
            }
        ));
        flow.send_email_code().await.unwrap();
        let step = flow
            .submit_two_factor(TwoFactorProvider::Email, z("123456"))
            .await
            .unwrap();
        assert_eq!(step, LoginStep::Done);
        let requests = h.await.unwrap();
        assert!(requests[2].contains("send-email-login"));
        assert!(body(&requests[2]).contains("masterPasswordHash"));
        assert_eq!(
            form(&requests[3]).get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
    }

    #[tokio::test]
    async fn unsupported_providers_fail() {
        use TwoFactorProvider::*;
        assert_eq!(
            supported_providers(&[YubiKey, Duo, WebAuthn, OrganizationDuo]).unwrap(),
            vec![Duo, WebAuthn, OrganizationDuo]
        );
        assert!(matches!(
            supported_providers(&[YubiKey, Other(5)]),
            Err(Error::Protocol("unsupported two-factor provider"))
        ));
        let (base, _h) = fake_identity(vec![
            ("200 OK", PRELOGIN.into()),
            ("400 Bad Request", UNSUPPORTED.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        assert!(matches!(
            flow.start_password("a@b.c", z("pw")).await,
            Err(Error::Protocol("unsupported two-factor provider"))
        ));
    }

    #[tokio::test]
    async fn webauthn_on_self_hosted_is_flagged() {
        let (base, _h) = fake_identity(vec![
            ("200 OK", PRELOGIN.into()),
            ("400 Bad Request", WEBAUTHN.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        let step = flow.start_password("a@b.c", z("pw")).await.unwrap();
        assert_eq!(
            step,
            LoginStep::NeedsTwoFactor {
                providers: vec![
                    TwoFactorProvider::Authenticator,
                    TwoFactorProvider::WebAuthn
                ],
                email_sent_by_server: false,
                self_hosted_webauthn: true,
            }
        );
        let url = flow.webauthn_url().unwrap();
        assert_eq!(url.path(), "/webauthn-connector.html");
        assert!(flow.duo_url(TwoFactorProvider::Duo).is_err());
    }

    #[tokio::test]
    async fn api_key_asks_master_password() {
        let (base, h) = fake_identity(vec![
            ("200 OK", TOKEN.into()),
            ("200 OK", sync_json("k@b.c", "pw")),
            ("200 OK", PRELOGIN.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        let step = flow.start_api_key("user.x", z("secret")).await.unwrap();
        assert_eq!(step, LoginStep::NeedsMasterPassword);
        // A wrong password is refused and the step stays.
        assert!(matches!(
            flow.submit_master_password(z("wrong")).await,
            Err(Error::InvalidCredentials)
        ));
        let step = flow.submit_master_password(z("pw")).await.unwrap();
        assert_eq!(step, LoginStep::Done);
        let requests = h.await.unwrap();
        assert_eq!(
            form(&requests[0]).get("grant_type").map(String::as_str),
            Some("client_credentials")
        );
        let done = flow.into_done().unwrap();
        assert_eq!(done.email, "k@b.c");
        assert_eq!(done.kdf, kdf());
    }

    #[tokio::test]
    async fn rounds_are_limited() {
        let mut responses = vec![("200 OK", PRELOGIN.to_string())];
        responses.extend(
            (0..MAX_SECOND_FACTOR_ROUNDS).map(|_| ("400 Bad Request", NEW_DEVICE.to_string())),
        );
        let (base, h) = fake_identity(responses).await;
        let mut flow = flow_at(base);
        let mut step = flow.start_password("a@b.c", z("pw")).await;
        for _ in 1..MAX_SECOND_FACTOR_ROUNDS {
            assert!(matches!(step, Ok(LoginStep::NeedsNewDeviceCode)));
            step = flow.submit_new_device_code(z("1")).await;
        }
        assert!(matches!(
            step,
            Err(Error::Protocol("too many second-factor rounds"))
        ));
        // The flow is over: no step to answer, and a later submit sends nothing.
        assert_eq!(flow.step(), None);
        assert!(matches!(
            flow.submit_new_device_code(z("1")).await,
            Err(Error::Protocol(_))
        ));
        assert!(matches!(flow.into_done(), Err(Error::Protocol(_))));
        assert_eq!(h.await.unwrap().len(), 1 + MAX_SECOND_FACTOR_ROUNDS);
    }

    #[tokio::test]
    async fn cancel_sso_drops_the_listener() {
        let mut flow =
            LoginFlow::new(Region::Us, DeviceIdentity::new_random(ClientId::Cli)).unwrap();
        flow.start_sso("org", None).await.unwrap();
        let port = flow.sso_port().unwrap();
        flow.cancel_sso();
        assert_eq!(flow.sso_port(), None);
        // The port is free again, and there is nothing to wait for.
        drop(std::net::TcpListener::bind(("127.0.0.1", port)).unwrap());
        assert!(matches!(flow.wait_sso().await, Err(Error::Protocol(_))));
        // A new SSO start works.
        flow.start_sso("org", None).await.unwrap();
        flow.cancel_sso();
    }

    #[tokio::test]
    async fn finish_before_done_is_protocol_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = AccountStore::open(dir.path().join("qv")).unwrap();
        let mut flow =
            LoginFlow::new(Region::Us, DeviceIdentity::new_random(ClientId::Cli)).unwrap();
        // No step was started: nothing to submit.
        assert!(matches!(
            flow.submit_two_factor(TwoFactorProvider::Authenticator, z("1"))
                .await,
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            flow.submit_master_password(z("pw")).await,
            Err(Error::Protocol(_))
        ));
        assert!(matches!(flow.wait_sso().await, Err(Error::Protocol(_))));
        assert!(matches!(flow.finish(&store).await, Err(Error::Protocol(_))));
        let flow = LoginFlow::new(Region::Us, DeviceIdentity::new_random(ClientId::Cli)).unwrap();
        assert!(matches!(flow.into_done(), Err(Error::Protocol(_))));
    }

    #[tokio::test]
    async fn debug_shows_only_the_step() {
        let (base, _h) = fake_identity(vec![
            ("200 OK", PRELOGIN.into()),
            ("400 Bad Request", TWO_FACTOR.into()),
        ])
        .await;
        let mut flow = flow_at(base);
        flow.start_password("secret-user@b.c", z("hunter2"))
            .await
            .unwrap();
        let text = format!("{flow:?}");
        assert!(text.contains("NeedsTwoFactor"), "{text}");
        assert!(!text.contains("secret-user") && !text.contains("hunter2"));
        assert!(!text.contains("masterPasswordHash"));
    }

    #[test]
    fn device_file_keeps_id_and_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("qv");
        let path = root.join("device.json");
        let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let stored = || -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
        };
        let a = load_or_create_device(&root, ClientId::Cli).unwrap();
        assert_eq!(mode(), 0o600);
        let s = stored();
        assert_eq!(s.as_object().unwrap().len(), 2);
        assert_eq!(s["client_id"], "cli");
        assert_eq!(s["id"], a.id.to_string());
        assert_eq!(a.name, "QuickVault");

        // A new client id keeps the device id.
        let b = load_or_create_device(&root, ClientId::Desktop).unwrap();
        assert_eq!(b.id, a.id);
        assert_eq!((b.client_id, b.device_type), (ClientId::Desktop, 7));
        assert_eq!(stored()["client_id"], "desktop");
        assert_eq!(stored()["id"], a.id.to_string());

        // A loose mode is tightened.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let c = load_or_create_device(&root, ClientId::Cli).unwrap();
        assert_eq!(c.id, a.id);
        assert_eq!(mode(), 0o600);
    }
}
