//! The `Login` object: one login, step by step (the core `LoginFlow`).

use std::sync::Arc;

use quickvault_core::account::{LoginDone, LoginFlow, LoginStep as CoreStep};
use quickvault_core::api::identity::TwoFactorProvider as CoreProvider;
use quickvault_core::api::Region;
use quickvault_core::device::DeviceIdentity;
use quickvault_core::Error;
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::types::{account_uuid, LoginStep, ServerChoice, TwoFactorProvider};
use crate::vault::Vault;

/// The login was finished (or given to `resume_session`): start a new `Login`.
const FINISHED: &str = "login is finished";
/// `wait_sso` after `cancel_sso`.
const SSO_CANCELLED: &str = "SSO cancelled";

struct State {
    /// `None` after `finish` and after `Vault::resume_session` took it.
    flow: Option<LoginFlow>,
    /// The provider of the last `duo_url` call (Duo or OrganizationDuo).
    duo: Option<CoreProvider>,
    /// The cancel generation when the last `start_sso` ran: a `cancel_sso` after it
    /// cancels that SSO, also when `wait_sso` was not called yet.
    sso_generation: u64,
}

/// One login on one server, for a new account (`finish`) or for the session of an
/// existing one (`Vault::resume_session`). The methods are the core `LoginFlow` ones:
/// start with `start_password`, `start_api_key` or `start_sso`, answer each `LoginStep`,
/// then `finish`. A failed call keeps the step, so the user can try again. After the
/// round cap error the login is over: `step()` is `None` and only a new start goes on.
///
/// The methods are async and run one at a time (an inner async lock). `wait_sso` holds
/// the login until the browser comes back or it times out (five minutes). The Swift side
/// cannot cancel an async call, so call `cancel_sso` to stop it: it does not need the
/// inner lock, `wait_sso` then returns at once, and the callback port is free again.
///
/// For `Vault::resume_session`, make the login with `for_account`: it uses the
/// account's own server and device identity.
#[derive(uniffi::Object)]
pub struct Login {
    vault: Arc<Vault>,
    state: tokio::sync::Mutex<State>,
    /// Bumped by `cancel_sso`, outside the state lock.
    cancel: watch::Sender<u64>,
    /// The account of a `for_account` login.
    account: Option<Uuid>,
    /// The vault's lock generation when the login was made: a lock after it makes
    /// `finish` add the account locked (ruling R19).
    lock_generation: u64,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").finish_non_exhaustive()
    }
}

fn finished() -> VaultError {
    VaultError::other(FINISHED)
}

impl Login {
    #[cfg(test)]
    pub(crate) fn lock_generation_for_tests(&self) -> u64 {
        self.lock_generation
    }

    #[cfg(test)]
    pub(crate) async fn state_has_flow(&self) -> bool {
        self.state.lock().await.flow.is_some()
    }

    fn build(
        vault: Arc<Vault>,
        region: Region,
        device: DeviceIdentity,
        account: Option<Uuid>,
    ) -> Result<Arc<Login>, VaultError> {
        let flow = LoginFlow::new(region, device)?;
        let lock_generation = vault.lock_generation();
        Ok(Arc::new(Login {
            vault,
            state: tokio::sync::Mutex::new(State {
                flow: Some(flow),
                duo: None,
                sso_generation: 0,
            }),
            cancel: watch::Sender::new(0),
            account,
            lock_generation,
        }))
    }

    /// Takes the flow for `Vault::resume_session` of `account`, whose header names
    /// `region` and `device`. Nothing is taken (the login stays usable) when the login is
    /// for another account or another server or device (`Protocol("login does not match
    /// the account")`), or not at `LoginStep::Done`.
    pub(crate) async fn take_done_for(
        &self,
        account: Uuid,
        region: &Region,
        device: &DeviceIdentity,
    ) -> Result<LoginDone, VaultError> {
        let mut st = self.state.lock().await;
        if let Some(flow) = st.flow.as_ref() {
            let matches = self.account.is_none_or(|a| a == account)
                && flow.region() == region
                && flow.device().id == device.id
                && flow.device().client_id == device.client_id;
            if !matches {
                return Err(Error::Protocol("login does not match the account").into());
            }
        }
        match st.flow.as_ref().and_then(LoginFlow::step) {
            Some(CoreStep::Done) => {}
            None if st.flow.is_none() => return Err(finished()),
            _ => return Err(VaultError::other("unexpected login step")),
        }
        let flow = st.flow.take().ok_or_else(finished)?;
        Ok(flow.into_done()?)
    }
}

/// Runs `$body` with the flow of a locked state, or `FINISHED`.
macro_rules! with_flow {
    ($self:ident, $flow:ident => $body:expr) => {{
        let mut st = $self.state.lock().await;
        let $flow = st.flow.as_mut().ok_or_else(finished)?;
        $body
    }};
}

#[uniffi::export(async_runtime = "tokio")]
impl Login {
    /// A login on `server` with this Mac's device identity. An unsafe or unreadable
    /// server address is `InsecureServerUrl`.
    #[uniffi::constructor]
    pub fn new(vault: Arc<Vault>, server: ServerChoice) -> Result<Arc<Login>, VaultError> {
        let region = server.region()?;
        let device = vault.device.clone();
        Login::build(vault, region, device, None)
    }

    /// A login for `Vault::resume_session` of one account: its server, device id and
    /// client id come from the account's header (not from the device file, not from user
    /// input). An unknown account is `UnknownAccount`.
    #[uniffi::constructor]
    pub fn for_account(vault: Arc<Vault>, account_id: String) -> Result<Arc<Login>, VaultError> {
        let id = account_uuid(&account_id)?;
        let (region, device) = vault.resume_target(id)?;
        Login::build(vault, region, device, Some(id))
    }

    /// Stops a pending SSO: a running `wait_sso` returns `Other("SSO cancelled")` at
    /// once, and the callback port is free again. Also works before `wait_sso` was
    /// called (that call then returns the same error). A new `start_sso` starts over.
    /// Does not wait for the login's inner lock.
    pub fn cancel_sso(&self) {
        self.cancel.send_modify(|g| *g = g.wrapping_add(1));
        // No `wait_sso` runs: drop the listener now. (A running one drops it itself.)
        if let Ok(mut st) = self.state.try_lock() {
            if let Some(flow) = st.flow.as_mut() {
                flow.cancel_sso();
            }
        }
    }

    /// The step the last call returned. `None` before a start, after the round cap
    /// error, and after `finish`.
    pub async fn step(&self) -> Option<LoginStep> {
        let st = self.state.lock().await;
        st.flow
            .as_ref()
            .and_then(LoginFlow::step)
            .cloned()
            .map(Into::into)
    }

    pub async fn start_password(
        &self,
        email: String,
        password: String,
    ) -> Result<LoginStep, VaultError> {
        let password = Zeroizing::new(password);
        with_flow!(self, flow => Ok(flow.start_password(&email, password).await?.into()))
    }

    /// Personal API key; the next step is `NeedsMasterPassword`.
    pub async fn start_api_key(
        &self,
        client_id: String,
        client_secret: String,
    ) -> Result<LoginStep, VaultError> {
        let client_secret = Zeroizing::new(client_secret);
        with_flow!(self, flow => Ok(flow.start_api_key(&client_id, client_secret).await?.into()))
    }

    /// Starts SSO and returns the address to open in the browser. Then call `wait_sso`.
    pub async fn start_sso(
        &self,
        identifier: String,
        email: Option<String>,
    ) -> Result<String, VaultError> {
        let mut st = self.state.lock().await;
        st.sso_generation = *self.cancel.borrow();
        let flow = st.flow.as_mut().ok_or_else(finished)?;
        Ok(flow
            .start_sso(&identifier, email.as_deref())
            .await?
            .to_string())
    }

    /// Waits up to five minutes for the browser to come back from SSO. `cancel_sso`
    /// stops it: then it is `Other("SSO cancelled")`.
    pub async fn wait_sso(&self) -> Result<LoginStep, VaultError> {
        let mut st = self.state.lock().await;
        let started = st.sso_generation;
        let mut cancelled = self.cancel.subscribe();
        let flow = st.flow.as_mut().ok_or_else(finished)?;
        if *cancelled.borrow_and_update() != started {
            flow.cancel_sso();
            return Err(VaultError::other(SSO_CANCELLED));
        }
        tokio::select! {
            r = flow.wait_sso() => Ok(r?.into()),
            // Dropping the `wait_sso` future drops the listener (the port is free).
            _ = cancelled.changed() => Err(VaultError::other(SSO_CANCELLED)),
        }
    }

    pub async fn submit_two_factor(
        &self,
        provider: TwoFactorProvider,
        token: String,
    ) -> Result<LoginStep, VaultError> {
        let token = Zeroizing::new(token);
        with_flow!(self, flow => Ok(flow.submit_two_factor(provider.into(), token).await?.into()))
    }

    /// Asks the server to mail an email code (see `email_sent_by_server`).
    pub async fn send_email_code(&self) -> Result<(), VaultError> {
        with_flow!(self, flow => Ok(flow.send_email_code().await?))
    }

    /// The Duo page to open for `provider` (Duo or OrganizationDuo).
    pub async fn duo_url(&self, provider: TwoFactorProvider) -> Result<String, VaultError> {
        let mut st = self.state.lock().await;
        let flow = st.flow.as_ref().ok_or_else(finished)?;
        let url = flow.duo_url(provider.into())?.to_string();
        st.duo = Some(provider.into());
        Ok(url)
    }

    /// The address the Duo page returned to (pasted by the user). Uses the provider of
    /// the last `duo_url` call, else the step's first Duo provider.
    pub async fn submit_duo_result(&self, pasted: String) -> Result<LoginStep, VaultError> {
        let pasted = Zeroizing::new(pasted);
        let token = LoginFlow::parse_duo_result(&pasted)?;
        let mut st = self.state.lock().await;
        let remembered = st.duo;
        let flow = st.flow.as_mut().ok_or_else(finished)?;
        let provider = remembered
            .or_else(|| match flow.step() {
                Some(CoreStep::NeedsTwoFactor { providers, .. }) => providers
                    .iter()
                    .copied()
                    .find(|p| matches!(p, CoreProvider::Duo | CoreProvider::OrganizationDuo)),
                _ => None,
            })
            .ok_or_else(|| VaultError::other("unexpected login step"))?;
        Ok(flow.submit_two_factor(provider, token).await?.into())
    }

    /// The WebAuthn connector page for the current challenge.
    pub async fn webauthn_url(&self) -> Result<String, VaultError> {
        let st = self.state.lock().await;
        let flow = st.flow.as_ref().ok_or_else(finished)?;
        Ok(flow.webauthn_url()?.to_string())
    }

    /// The address the WebAuthn connector returned to (pasted by the user).
    pub async fn submit_webauthn_result(&self, pasted: String) -> Result<LoginStep, VaultError> {
        let pasted = Zeroizing::new(pasted);
        let data = LoginFlow::parse_webauthn_result(&pasted)?;
        with_flow!(self, flow => Ok(flow.submit_two_factor(CoreProvider::WebAuthn, data).await?.into()))
    }

    pub async fn submit_new_device_code(&self, code: String) -> Result<LoginStep, VaultError> {
        let code = Zeroizing::new(code);
        with_flow!(self, flow => Ok(flow.submit_new_device_code(code).await?.into()))
    }

    /// API key and SSO logins: the master password, to decrypt.
    pub async fn submit_master_password(&self, password: String) -> Result<LoginStep, VaultError> {
        let password = Zeroizing::new(password);
        with_flow!(self, flow => Ok(flow.submit_master_password(password).await?.into()))
    }

    /// Creates the account (a first sync, then the encrypted files), adds it to the
    /// vault unlocked, and returns its id. Only after `LoginStep::Done`. The login is used
    /// up, also on error. The same user on the same server again is `AccountExists`. A
    /// lock event after the login was made adds the account locked (it is listed and
    /// unlocks with the master password).
    pub async fn finish(&self) -> Result<String, VaultError> {
        let mut st = self.state.lock().await;
        if !matches!(
            st.flow.as_ref().map(LoginFlow::step),
            Some(Some(CoreStep::Done))
        ) {
            return Err(match st.flow {
                None => finished(),
                Some(_) => VaultError::other("unexpected login step"),
            });
        }
        let flow = st.flow.take().ok_or_else(finished)?;
        drop(st);
        let account = flow.finish(&self.vault.login_store).await?;
        self.vault.race_point();
        let id = self.vault.manager_add(account, self.lock_generation)?;
        Ok(id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn vault() -> (tempfile::TempDir, Arc<Vault>) {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        (dir, v)
    }

    #[test]
    fn unsafe_server_address_is_refused() {
        let (_dir, v) = vault();
        for url in [
            "not a url",
            "http://example.com/",
            "https://user:pw@example.com/",
        ] {
            let r = Login::new(v.clone(), ServerChoice::SelfHosted { url: url.into() });
            assert_eq!(r.err(), Some(VaultError::InsecureServerUrl), "{url}");
        }
        assert!(Login::new(v, ServerChoice::Eu).is_ok());
    }

    async fn sso_port(login: &Login) -> u16 {
        let st = login.state.lock().await;
        st.flow.as_ref().unwrap().sso_port().unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_sso_releases_port_and_unblocks() {
        let (_dir, v) = vault();
        let login = Login::new(v, ServerChoice::Us).unwrap();
        login.start_sso("org".into(), None).await.unwrap();
        let port = sso_port(&login).await;
        let waiting = tokio::spawn({
            let login = login.clone();
            async move { login.wait_sso().await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        // `wait_sso` holds the login; `cancel_sso` does not need it.
        assert!(login.state.try_lock().is_err());
        let start = Instant::now();
        login.cancel_sso();
        let r = tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .expect("wait_sso returns within 1 s")
            .unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(r, Err(VaultError::other("SSO cancelled")));
        // The port is free again.
        drop(std::net::TcpListener::bind(("127.0.0.1", port)).unwrap());

        // SSO can start again; a cancel before `wait_sso` frees the port too, and the
        // later `wait_sso` reports the cancel at once.
        login.start_sso("org".into(), None).await.unwrap();
        let port = sso_port(&login).await;
        login.cancel_sso();
        drop(std::net::TcpListener::bind(("127.0.0.1", port)).unwrap());
        assert_eq!(
            login.wait_sso().await,
            Err(VaultError::other("SSO cancelled"))
        );
        assert_eq!(login.step().await, None);
    }

    #[test]
    fn for_account_uses_header_device_and_region() {
        let dir = tempfile::tempdir().unwrap();
        let url: url::Url = "https://vault.example.org/base/".parse().unwrap();
        let h = crate::vault::tests::seed_header(dir.path(), Region::SelfHosted(url));
        let v = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
        let login = Login::for_account(v.clone(), h.account_id.to_string()).unwrap();
        assert_eq!(login.account, Some(h.account_id));
        let st = login.state.try_lock().unwrap();
        let flow = st.flow.as_ref().unwrap();
        assert_eq!(flow.region(), &h.region);
        assert_eq!(flow.device().id, h.device_id);
        assert_eq!(flow.device().client_id, h.client_id);
        // Not the device file's identity.
        assert_ne!(flow.device().id, v.device.id);
        for bad in ["not-a-uuid".to_string(), Uuid::new_v4().to_string()] {
            assert_eq!(
                Login::for_account(v.clone(), bad).err(),
                Some(VaultError::UnknownAccount)
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn finish_before_done_keeps_the_login() {
        let (_dir, v) = vault();
        let login = Login::new(v.clone(), ServerChoice::Us).unwrap();
        assert_eq!(login.step().await, None);
        assert_eq!(
            login.finish().await,
            Err(VaultError::other("unexpected login step"))
        );
        assert_eq!(
            login.submit_new_device_code("1".into()).await,
            Err(VaultError::Other {
                message: "protocol error: unexpected login step".into()
            })
        );
        // Not used up: resume_session refuses it (no such account) and keeps it.
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            v.resume_session(id, login.clone()).await,
            Err(VaultError::UnknownAccount)
        );
        assert!(login.state.lock().await.flow.is_some());
        assert_eq!(
            login
                .submit_duo_result("https://x.test/?code=a&state=b".into())
                .await,
            Err(VaultError::other("unexpected login step"))
        );
    }
}
