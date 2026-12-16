//! The `Login` object: one login, step by step (the core `LoginFlow`).

use std::sync::Arc;

use quickvault_core::account::{LoginDone, LoginFlow, LoginStep as CoreStep};
use quickvault_core::api::identity::TwoFactorProvider as CoreProvider;
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::types::{LoginStep, ServerChoice, TwoFactorProvider};
use crate::vault::Vault;

/// The login was finished (or given to `resume_session`): start a new `Login`.
const FINISHED: &str = "login is finished";

struct State {
    /// `None` after `finish` and after `Vault::resume_session` took it.
    flow: Option<LoginFlow>,
    /// The provider of the last `duo_url` call (Duo or OrganizationDuo).
    duo: Option<CoreProvider>,
}

/// One login on one server, for a new account (`finish`) or for the session of an
/// existing one (`Vault::resume_session`). The methods are the core `LoginFlow` ones:
/// start with `start_password`, `start_api_key` or `start_sso`, answer each `LoginStep`,
/// then `finish`. A failed call keeps the step, so the user can try again. After the
/// round cap error the login is over: `step()` is `None` and only a new start goes on.
///
/// The methods are async and run one at a time (an inner async lock): `wait_sso` holds
/// the login until the browser comes back or it times out (cancel the call to stop it).
#[derive(uniffi::Object)]
pub struct Login {
    vault: Arc<Vault>,
    state: tokio::sync::Mutex<State>,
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
    /// Takes the flow for `Vault::resume_session`: only after `LoginStep::Done`.
    pub(crate) async fn take_done(&self) -> Result<LoginDone, VaultError> {
        let mut st = self.state.lock().await;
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
        let flow = LoginFlow::new(server.region()?, vault.device.clone())?;
        Ok(Arc::new(Login {
            vault,
            state: tokio::sync::Mutex::new(State {
                flow: Some(flow),
                duo: None,
            }),
        }))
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
        with_flow!(self, flow => Ok(flow.start_sso(&identifier, email.as_deref()).await?.to_string()))
    }

    /// Waits up to five minutes for the browser to come back from SSO.
    pub async fn wait_sso(&self) -> Result<LoginStep, VaultError> {
        with_flow!(self, flow => Ok(flow.wait_sso().await?.into()))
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
    /// up, also on error. The same user on the same server again is `AccountExists`.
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
        let id = self.vault.manager_add(account)?;
        Ok(id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // Not used up: resume_session refuses it the same way and keeps it.
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            v.resume_session(id, login.clone()).await,
            Err(VaultError::other("unexpected login step"))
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
