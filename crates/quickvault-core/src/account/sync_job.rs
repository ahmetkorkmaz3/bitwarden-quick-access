//! A sync split in three steps, so the network part runs without the manager's lock:
//! `AccountManager::sync_begin` copies what the job needs, `SyncJob::run` talks to the
//! server (it never writes to disk), and `AccountManager::sync_apply` writes the result.

use std::fmt;

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::api::sync::SyncResponse;
use crate::api::ApiClient;
use crate::crypto::{decrypt_private_key, EncString, Kdf, SymmetricKey};
use crate::device::DeviceIdentity;
use crate::{Error, Result};

/// The network part of one sync. It owns copies of everything it needs (the tokens and
/// the user key zero themselves on drop), so it is `Send + 'static` and runs without a
/// borrow of the manager.
pub struct SyncJob {
    pub(crate) account: Uuid,
    /// The unlock epoch of the account when the job began.
    pub(crate) epoch: u64,
    device: DeviceIdentity,
    /// The stored revision: the same revision on the server means nothing changed.
    revision: Option<i64>,
    user_id: Uuid,
    /// The unlock data of the header: the KDF salt (email), the KDF and the protected user
    /// key. A sync may bring a new protected key; the job decides if the header takes it.
    unlock: HeaderUnlock,
    access_token: Option<Zeroizing<String>>,
    /// Empty after a log out: the job then fails with `SessionExpired`, offline.
    refresh_token: Zeroizing<String>,
    user_key: SymmetricKey,
    /// A refresh token the server rotated during the job.
    new_refresh_token: Option<Zeroizing<String>>,
    /// True when the job changed `access_token` (a refresh, or a refused refresh).
    access_token_changed: bool,
}

/// The unlock data of an account header (no secret).
#[derive(Clone)]
pub(crate) struct HeaderUnlock {
    pub(crate) email: String,
    pub(crate) kdf: Kdf,
    pub(crate) protected_user_key: EncString,
}

/// What the server sent, before it is applied.
pub(crate) enum Fetched {
    /// The revision date is the stored one: no full sync ran.
    Unchanged,
    Changed {
        revision: i64,
        raw: Zeroizing<String>,
        vault: Box<SyncResponse>,
        /// The KDF and protected user key the header takes, or `None` to keep its own.
        unlock: Option<(Kdf, EncString)>,
    },
}

/// What the new sync data says about the user key in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyProof {
    /// A value sealed with the user key opened: the key is still the account's key.
    Opened,
    /// Values sealed with the user key exist, and none opened (MAC failure): the user key
    /// was rotated on the server.
    Failed,
    /// Nothing in the data is sealed with the user key alone: no proof either way.
    Nothing,
}

/// Checks the user key against the new data. The private key is the proof when the
/// profile has one. Without it (older accounts), the personal items (their item key, or
/// their name) and the folders are tried: one that opens is enough, so one bad item never
/// counts as a rotation. A value that fails for another reason than the MAC (corrupt) is
/// not counted.
fn key_proof(vault: &SyncResponse, user_key: &SymmetricKey) -> KeyProof {
    if let Some(p) = &vault.profile.private_key {
        return match decrypt_private_key(p, user_key) {
            Ok(_) => KeyProof::Opened,
            Err(_) => KeyProof::Failed,
        };
    }
    let personal = vault
        .ciphers
        .iter()
        .filter(|c| c.organization_id.is_none())
        .map(|c| c.key.as_ref().unwrap_or(&c.name));
    let folders = vault.folders.iter().map(|f| &f.name);
    let mut failed = false;
    for e in personal.chain(folders) {
        match e.decrypt(user_key) {
            Ok(_) => return KeyProof::Opened,
            Err(Error::MacMismatch) => failed = true,
            Err(_) => {}
        }
    }
    if failed {
        KeyProof::Failed
    } else {
        KeyProof::Nothing
    }
}

fn normalize(s: &str) -> String {
    s.trim().to_lowercase()
}

/// The result of `SyncJob::run`. Give it to `AccountManager::sync_apply`.
///
/// Do not drop it without `sync_apply`: it may hold a refresh token that the server
/// rotated during the job. The server may already refuse the old one, so a dropped
/// `SyncDone` can end the session.
#[must_use = "give it to AccountManager::sync_apply, or a rotated refresh token is lost"]
pub struct SyncDone {
    pub(crate) account: Uuid,
    pub(crate) epoch: u64,
    /// The job's copy of the user key: it seals a rotated refresh token when the account
    /// was locked while the job ran.
    pub(crate) user_key: SymmetricKey,
    /// A refresh token the server rotated. It is written in every case.
    pub(crate) refresh_token: Option<Zeroizing<String>>,
    /// The access token at the end of the job, when the job changed it.
    pub(crate) access_token: Option<Option<Zeroizing<String>>>,
    pub(crate) result: Result<Fetched>,
}

impl fmt::Debug for SyncJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncJob")
            .field("account", &self.account)
            .field("epoch", &self.epoch)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for SyncDone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncDone")
            .field("account", &self.account)
            .field("epoch", &self.epoch)
            .field("ok", &self.result.is_ok())
            .finish_non_exhaustive()
    }
}

/// A refresh that the server refuses (400 / 401) means the session is over.
fn refresh_err(e: Error) -> Error {
    match e {
        Error::Server {
            status: 400 | 401, ..
        }
        | Error::InvalidCredentials => Error::SessionExpired,
        other => other,
    }
}

fn is_unauthorized(e: &Error) -> bool {
    matches!(e, Error::Server { status: 401, .. })
}

impl SyncJob {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        account: Uuid,
        epoch: u64,
        device: DeviceIdentity,
        revision: Option<i64>,
        user_id: Uuid,
        unlock: HeaderUnlock,
        access_token: Option<Zeroizing<String>>,
        refresh_token: Zeroizing<String>,
        user_key: SymmetricKey,
    ) -> SyncJob {
        SyncJob {
            account,
            epoch,
            device,
            revision,
            user_id,
            unlock,
            access_token,
            refresh_token,
            user_key,
            new_refresh_token: None,
            access_token_changed: false,
        }
    }

    /// Talks to the server: the revision date first, the full sync only when it changed.
    /// On 401 it refreshes once and retries. It never writes to disk and needs no lock.
    pub async fn run(mut self, client: &ApiClient) -> SyncDone {
        let result = self.fetch(client).await;
        SyncDone {
            account: self.account,
            epoch: self.epoch,
            user_key: self.user_key,
            refresh_token: self.new_refresh_token,
            access_token: self.access_token_changed.then_some(self.access_token),
            result,
        }
    }

    async fn fetch(&mut self, client: &ApiClient) -> Result<Fetched> {
        let mut refreshed = false;
        let revision = self
            .authorized(client, &mut refreshed, |t| async move {
                client.revision_date(&t).await
            })
            .await?;
        if self.revision == Some(revision) {
            return Ok(Fetched::Unchanged);
        }
        let raw = self
            .authorized(client, &mut refreshed, |t| async move {
                client.sync_raw(&t).await
            })
            .await?;
        let vault = SyncResponse::from_json(&raw)?;
        if vault.profile.id != self.user_id {
            return Err(Error::Protocol("sync profile belongs to another user"));
        }
        // A user key that no longer opens the account's data means it was rotated on the
        // server. The cache would then be sealed with a dead key: nothing is applied.
        let proof = key_proof(&vault, &self.user_key);
        if proof == KeyProof::Failed {
            return Err(Error::KeyRotated);
        }
        let unlock = if proof == KeyProof::Opened {
            self.new_unlock_data(client, &vault).await
        } else {
            None
        };
        Ok(Fetched::Changed {
            revision,
            raw,
            vault: Box::new(vault),
            unlock,
        })
    }

    /// The KDF and protected user key the header should take after a sync, or `None` to
    /// keep the ones it has. Call it only when the new data proved the user key.
    ///
    /// A new protected user key means the master password (or the KDF) changed on the
    /// server; the user key stays the same. `userDecryption.masterPasswordUnlock` wins (it
    /// carries the KDF and the salt). Older servers send the key in the profile only; the
    /// KDF is then read with a prelogin, so the new key is never paired with an old KDF. A
    /// failed prelogin keeps the old data (the old password still unlocks offline). When
    /// the salt (or the profile email) is not the header email, the data is not used: the
    /// header has no separate salt.
    async fn new_unlock_data(
        &self,
        client: &ApiClient,
        vault: &SyncResponse,
    ) -> Option<(Kdf, EncString)> {
        let h = &self.unlock;
        match &vault.master_password_unlock {
            Some(m) if normalize(&m.salt) == normalize(&h.email) => {
                let new = (m.kdf.clone(), m.protected_user_key.clone());
                (new.0 != h.kdf || new.1 != h.protected_user_key).then_some(new)
            }
            Some(_) => None,
            None => {
                let key = vault.profile.protected_user_key().ok()?;
                if *key == h.protected_user_key
                    || normalize(&vault.profile.email) != normalize(&h.email)
                {
                    return None;
                }
                let kdf = client.prelogin(&h.email).await.ok()?;
                Some((kdf, key.clone()))
            }
        }
    }

    /// A usable access token: the one the job has, or a new one from the refresh token
    /// when there is none or `force` is set. A refused refresh is `SessionExpired`.
    async fn access_token(&mut self, client: &ApiClient, force: bool) -> Result<Zeroizing<String>> {
        if !force {
            if let Some(t) = &self.access_token {
                return Ok(t.clone());
            }
        }
        self.access_token = None;
        self.access_token_changed = true;
        let current = self
            .new_refresh_token
            .as_ref()
            .unwrap_or(&self.refresh_token);
        if current.is_empty() {
            // Logged out: there is no session to refresh. No request is sent.
            return Err(Error::SessionExpired);
        }
        let t = client
            .refresh(current, &self.device)
            .await
            .map_err(refresh_err)?;
        if !t.refresh_token.is_empty() && t.refresh_token != *current {
            self.new_refresh_token = Some(t.refresh_token.clone());
        }
        self.access_token = Some(t.access_token.clone());
        Ok(t.access_token.clone())
    }

    /// Runs one authorized call. On 401 it refreshes once (per job) and retries; a second
    /// 401 means the session is gone.
    async fn authorized<T, F, Fut>(
        &mut self,
        client: &ApiClient,
        refreshed: &mut bool,
        call: F,
    ) -> Result<T>
    where
        F: Fn(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let token = self.access_token(client, false).await?;
        match call(token).await {
            Err(e) if is_unauthorized(&e) => {
                if *refreshed {
                    return Err(Error::SessionExpired);
                }
                *refreshed = true;
                let token = self.access_token(client, true).await?;
                match call(token).await {
                    Err(e) if is_unauthorized(&e) => Err(Error::SessionExpired),
                    r => r,
                }
            }
            r => r,
        }
    }
}
