use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use super::policy::max_vault_timeout;
use super::{Clock, SystemClock};
use crate::api::environment::Region;
use crate::api::identity::TokenResponse;
use crate::api::sync::SyncResponse;
use crate::api::ApiClient;
use crate::crypto::{
    decrypt_private_key, derive_master_key_async, EncString, Kdf, MasterKey, SymmetricKey,
};
use crate::device::DeviceIdentity;
use crate::session::KeyChain;
use crate::store::{AccountHeader, AccountStore, SealedState};
use crate::vault::decrypt::{self, FieldRef, ItemId, ItemSummary, RepromptGrant, RevealPurpose};
use crate::vault::search::UsageStats;
use crate::vault::totp::{parse_totp, seconds_remaining, totp_code};
use crate::{Error, Result};

/// What one `Account::sync` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncOutcome {
    /// False when the server revision was unchanged and no full sync ran.
    pub changed: bool,
    /// Items that are usable (have a summary).
    pub items: usize,
    /// Items left out: they did not parse or did not decrypt.
    pub skipped: usize,
    /// Organizations whose key could not be decrypted.
    pub failed_orgs: usize,
}

/// How the stored items of an unlocked account split up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemCounts {
    /// All items in the stored vault, trash included.
    pub stored: usize,
    /// Items in the trash. They have no summary.
    pub trashed: usize,
    /// Items that are usable (have a summary).
    pub usable: usize,
    /// Items left out: they did not parse or did not decrypt.
    pub skipped: usize,
    /// Organizations whose key could not be decrypted.
    pub failed_orgs: usize,
}

/// One account. Locked, it holds only the plaintext header. Unlocked, it also holds the
/// key chain, the encrypted vault, the item summaries, the sealed state and the access
/// token, all in memory only.
pub struct Account {
    header: AccountHeader,
    clock: Arc<dyn Clock>,
    unlocked: Option<Unlocked>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("header", &self.header)
            .field("unlocked", &self.unlocked.is_some())
            .finish_non_exhaustive()
    }
}

/// The in-memory state of an unlocked account. The keys, tokens and refresh token zero
/// themselves on drop; `Drop` below also zeroes the decrypted summary text.
struct Unlocked {
    keys: KeyChain,
    /// The vault as the server sent it: cipher fields are still encrypted. `reveal`
    /// decrypts one field at a time from here.
    vault: SyncResponse,
    /// Cipher id -> index in `vault.ciphers`.
    index: HashMap<Uuid, usize>,
    summaries: Vec<ItemSummary>,
    /// Ciphers that did not parse or did not decrypt.
    skipped: usize,
    sealed: SealedState,
    /// True when `sealed` holds a refresh token that is not on disk yet.
    sealed_dirty: bool,
    /// `None` after an offline unlock: the next sync gets one with the refresh token.
    access_token: Option<Zeroizing<String>>,
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        for s in &mut self.summaries {
            s.zeroize();
        }
    }
}

impl Unlocked {
    fn new(
        keys: KeyChain,
        vault: SyncResponse,
        account: Uuid,
        sealed: SealedState,
        access_token: Option<Zeroizing<String>>,
    ) -> Unlocked {
        let mut index = HashMap::with_capacity(vault.ciphers.len());
        let mut summaries = Vec::with_capacity(vault.ciphers.len());
        let mut skipped = vault.skipped_ciphers;
        for (i, raw) in vault.ciphers.iter().enumerate() {
            // An item in the trash is not usable: no summary, and `reveal` does not find it.
            if raw.deleted {
                continue;
            }
            // One bad item (or an item of an org whose key failed) never blocks the rest.
            match decrypt::summarize(raw, &keys, account) {
                Ok(s) => {
                    index.insert(raw.id, i);
                    summaries.push(s);
                }
                Err(_) => skipped += 1,
            }
        }
        Unlocked {
            keys,
            vault,
            index,
            summaries,
            skipped,
            sealed,
            sealed_dirty: false,
            access_token,
        }
    }

    fn outcome(&self, changed: bool) -> SyncOutcome {
        SyncOutcome {
            changed,
            items: self.summaries.len(),
            skipped: self.skipped,
            failed_orgs: self.keys.failed_orgs().len(),
        }
    }
}

const CORRUPT: Error = Error::Storage("corrupt store data");

/// The first decryption with a candidate key: a MAC failure means a wrong key. Any other
/// decryption or decode failure means corrupt data, not a wrong key.
fn wrong_key(e: Error) -> Error {
    match e {
        Error::MacMismatch => Error::InvalidCredentials,
        Error::Crypto(_) | Error::InvalidEncString(_) | Error::UnsupportedEncType(_) => CORRUPT,
        other => other,
    }
}

/// A decryption after the key was already proven: every crypto failure is corrupt data.
fn corrupt(e: Error) -> Error {
    match e {
        Error::MacMismatch
        | Error::Crypto(_)
        | Error::InvalidEncString(_)
        | Error::UnsupportedEncType(_) => CORRUPT,
        other => other,
    }
}

/// Normalizes an email the way the KDF salt does (`derive_master_key`).
fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Compares two byte strings in constant time (for equal lengths).
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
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

/// The KDF and protected user key the header should hold after a sync, or `None` to keep
/// the ones it has. `userDecryption.masterPasswordUnlock` wins (it carries the KDF too);
/// older servers only send the key in the profile, with the KDF unchanged. When the salt
/// is not the header email (the email changed on the server) the data is not used: the
/// header has no separate salt, so the old unlock data stays.
fn unlock_data(vault: &SyncResponse, email: &str, kdf: &Kdf) -> Option<(Kdf, EncString)> {
    let norm = |s: &str| s.trim().to_lowercase();
    match &vault.master_password_unlock {
        Some(m) if norm(&m.salt) == norm(email) => {
            Some((m.kdf.clone(), m.protected_user_key.clone()))
        }
        Some(_) => None,
        None => vault
            .profile
            .protected_user_key()
            .ok()
            .map(|k| (kdf.clone(), k.clone())),
    }
}

fn is_unauthorized(e: &Error) -> bool {
    matches!(e, Error::Server { status: 401, .. })
}

impl Account {
    /// A locked account from its stored header.
    pub fn locked(header: AccountHeader) -> Account {
        Account {
            header,
            clock: Arc::new(SystemClock),
            unlocked: None,
        }
    }

    /// Replaces the clock (tests, and the account manager's shared clock).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Account {
        self.clock = clock;
        self
    }

    pub fn header(&self) -> &AccountHeader {
        &self.header
    }

    pub fn id(&self) -> Uuid {
        self.header.account_id
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked.is_some()
    }

    fn state(&self) -> Result<&Unlocked> {
        self.unlocked.as_ref().ok_or(Error::Locked)
    }

    fn state_mut(&mut self) -> Result<&mut Unlocked> {
        self.unlocked.as_mut().ok_or(Error::Locked)
    }

    fn device(&self) -> DeviceIdentity {
        DeviceIdentity::with_id(self.header.device_id, self.header.client_id)
    }

    /// Makes the account after a successful login: syncs, takes the user id from the
    /// profile, writes the encrypted vault, the sealed state and then the header, and
    /// returns the account unlocked.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_from_login(
        store: &AccountStore,
        client: &ApiClient,
        region: Region,
        device: &DeviceIdentity,
        email: &str,
        kdf: Kdf,
        master_key: &MasterKey,
        token: TokenResponse,
    ) -> Result<Account> {
        // Revision first: a change between the two calls makes the next sync run again.
        let revision = client.revision_date(&token.access_token).await?;
        let raw = client.sync_raw(&token.access_token).await?;
        let vault = SyncResponse::from_json(&raw)?;
        let protected_user_key = match vault.profile.protected_user_key() {
            Ok(k) => k.clone(),
            Err(e) => token.key.clone().ok_or(e)?,
        };
        let user_key = master_key.decrypt_user_key(&protected_user_key)?;
        let header = AccountHeader {
            account_id: Uuid::new_v4(),
            user_id: vault.profile.id,
            region,
            email: email.to_string(),
            kdf,
            protected_user_key,
            client_id: device.client_id,
            device_id: device.id,
            last_sync_revision: Some(revision),
        };
        let sealed = SealedState {
            refresh_token: token.refresh_token.clone(),
            usage: UsageStats::new(),
        };
        store.save_vault(header.account_id, &raw, &user_key)?;
        store.save_state(header.account_id, &sealed, &user_key)?;
        // The header goes last: an account is listed only once all its files exist.
        store.save_header(&header)?;
        let keys = KeyChain::build(user_key, &vault.profile)?;
        let unlocked = Unlocked::new(
            keys,
            vault,
            header.account_id,
            sealed,
            Some(token.access_token.clone()),
        );
        Ok(Account {
            header,
            clock: Arc::new(SystemClock),
            unlocked: Some(unlocked),
        })
    }

    /// Offline unlock with the master password: the KDF settings and the protected user
    /// key come from the header. A wrong password is `InvalidCredentials`.
    pub async fn unlock_with_password(
        &mut self,
        store: &AccountStore,
        password: Zeroizing<String>,
    ) -> Result<()> {
        let master_key =
            derive_master_key_async(password, self.header.email.clone(), self.header.kdf.clone())
                .await?;
        let user_key = master_key
            .decrypt_user_key(&self.header.protected_user_key)
            .map_err(wrong_key)?;
        self.open(store, user_key)
    }

    /// Unlock with the user key itself (the Touch ID path). A wrong key fails the MAC of
    /// the sealed files and is `InvalidCredentials`.
    pub fn unlock_with_user_key(&mut self, store: &AccountStore, key: SymmetricKey) -> Result<()> {
        self.open(store, key)
    }

    fn open(&mut self, store: &AccountStore, user_key: SymmetricKey) -> Result<()> {
        let id = self.header.account_id;
        let sealed = store.load_state(id, &user_key).map_err(wrong_key)?;
        // The state file proved the key: a failure here is corruption, not a wrong key.
        let raw = store.load_vault(id, &user_key).map_err(corrupt)?;
        let vault = SyncResponse::from_json(&raw)?;
        drop(raw);
        if vault.profile.id != self.header.user_id {
            return Err(Error::Storage("vault belongs to another user"));
        }
        let keys = KeyChain::build(user_key, &vault.profile)?;
        self.unlocked = Some(Unlocked::new(keys, vault, id, sealed, None));
        Ok(())
    }

    /// The user key bytes, for the Secure Enclave wrap of Plan 3. `Locked` when locked.
    pub fn export_user_key(&self) -> Result<Zeroizing<Vec<u8>>> {
        Ok(self.state()?.keys.user_key().to_bytes())
    }

    /// Drops every decrypted value, the keys and the tokens. Only the header stays.
    pub fn lock(&mut self) {
        self.unlocked = None;
    }

    /// Takes the session of a new password login of the same user (after `SessionExpired`,
    /// for example when a password or email change on the server ended all sessions).
    ///
    /// `email`, `password` and `kdf` are the ones of the new login. The master key is
    /// derived here from the normalized `email` (the KDF salt), so the three values and the
    /// token's protected user key are proven to belong together: the key must unwrap to the
    /// user key in memory (compared in constant time). Only then the header takes the
    /// email, the KDF and the key in one `save_header`, the refresh token is sealed and the
    /// access token is kept. On any error the header is unchanged. The account must be
    /// unlocked.
    ///
    /// A password that does not open the token's key is `InvalidCredentials`. A key that
    /// opens but holds another user key is `KeyRotated`: the user key was rotated on the
    /// server, and only a new account (remove, then add) can follow it.
    pub async fn resume_session(
        &mut self,
        store: &AccountStore,
        email: &str,
        password: Zeroizing<String>,
        kdf: Kdf,
        token: TokenResponse,
    ) -> Result<()> {
        self.state()?;
        let email = normalize_email(email);
        let protected = token.key.clone().ok_or(Error::NoMasterPasswordKey)?;
        let master_key = derive_master_key_async(password, email.clone(), kdf.clone()).await?;
        let candidate = master_key
            .decrypt_user_key(&protected)
            .map_err(|e| match e {
                Error::MacMismatch => Error::InvalidCredentials,
                other => other,
            })?;
        let state = self.state()?;
        if !ct_eq(&state.keys.user_key().to_bytes(), &candidate.to_bytes()) {
            // The password opened the token's key, so it is right; the key inside is not the
            // one in memory. The user key was rotated on the server.
            return Err(Error::KeyRotated);
        }
        let mut header = self.header.clone();
        header.email = email;
        header.kdf = kdf;
        header.protected_user_key = protected;
        let id = header.account_id;
        let state = self.state_mut()?;
        let mut sealed = state.sealed.clone();
        sealed.refresh_token = token.refresh_token.clone();
        store.save_state(id, &sealed, state.keys.user_key())?;
        state.sealed = sealed;
        state.sealed_dirty = false;
        state.access_token = Some(token.access_token.clone());
        if header != self.header {
            store.save_header(&header)?;
            self.header = header;
        }
        Ok(())
    }

    /// Gets a usable access token: the one in memory, or a new one from the refresh token
    /// when there is none or `force` is set. A refused refresh is `SessionExpired`; the
    /// vault stays open. The new refresh token replaces the stored one.
    async fn access_token(
        &mut self,
        store: &AccountStore,
        client: &ApiClient,
        force: bool,
    ) -> Result<Zeroizing<String>> {
        let device = self.device();
        let id = self.header.account_id;
        let state = self.state_mut()?;
        if !force {
            if let Some(t) = &state.access_token {
                return Ok(t.clone());
            }
        }
        state.access_token = None;
        let t = client
            .refresh(&state.sealed.refresh_token, &device)
            .await
            .map_err(refresh_err)?;
        // Keep both new tokens in memory first: the server may already have rotated the old
        // refresh token, so losing the new one would end the session.
        state.access_token = Some(t.access_token.clone());
        if !t.refresh_token.is_empty() && t.refresh_token != state.sealed.refresh_token {
            state.sealed.refresh_token = t.refresh_token.clone();
            state.sealed_dirty = true;
        }
        if state.sealed_dirty {
            // A failed save is returned; the next sync tries again (see `sync`).
            store.save_state(id, &state.sealed, state.keys.user_key())?;
            state.sealed_dirty = false;
        }
        Ok(t.access_token.clone())
    }

    /// Runs one authorized call. On 401 it refreshes once (per `sync`) and retries; a
    /// second 401 means the session is gone.
    async fn authorized<T, F, Fut>(
        &mut self,
        store: &AccountStore,
        client: &ApiClient,
        refreshed: &mut bool,
        call: F,
    ) -> Result<T>
    where
        F: Fn(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let token = self.access_token(store, client, false).await?;
        match call(token).await {
            Err(e) if is_unauthorized(&e) => {
                if *refreshed {
                    return Err(Error::SessionExpired);
                }
                *refreshed = true;
                let token = self.access_token(store, client, true).await?;
                match call(token).await {
                    Err(e) if is_unauthorized(&e) => Err(Error::SessionExpired),
                    r => r,
                }
            }
            r => r,
        }
    }

    /// Syncs with the server. The revision date comes first; when it equals the stored one
    /// nothing else is fetched. Any failure keeps the vault open with the old data.
    pub async fn sync(&mut self, store: &AccountStore, client: &ApiClient) -> Result<SyncOutcome> {
        let id = self.header.account_id;
        let state = self.state_mut()?;
        // A refresh token that a previous sync could not write is written first.
        if state.sealed_dirty {
            store.save_state(id, &state.sealed, state.keys.user_key())?;
            state.sealed_dirty = false;
        }
        let mut refreshed = false;
        let revision = self
            .authorized(store, client, &mut refreshed, |t| async move {
                client.revision_date(&t).await
            })
            .await?;
        if self.header.last_sync_revision == Some(revision) {
            return Ok(self.state()?.outcome(false));
        }
        let raw = self
            .authorized(store, client, &mut refreshed, |t| async move {
                client.sync_raw(&t).await
            })
            .await?;
        let vault = SyncResponse::from_json(&raw)?;
        if vault.profile.id != self.header.user_id {
            return Err(Error::Protocol("sync profile belongs to another user"));
        }

        let id = self.header.account_id;
        let state = self.state_mut()?;
        let user_key = state.keys.user_key().clone();
        // A private key that the user key cannot open means the user key was rotated on
        // the server. The cache would then be sealed with a dead key: keep the old data and
        // report `KeyRotated` (the account must be added again).
        if let Some(p) = &vault.profile.private_key {
            if decrypt_private_key(p, &user_key).is_err() {
                return Err(Error::KeyRotated);
            }
        }
        store.save_vault(id, &raw, &user_key)?;
        drop(raw);

        let mut header = self.header.clone();
        header.last_sync_revision = Some(revision);
        // A new protected user key means the master password (or the KDF) changed on the
        // server. The user key stays the same, so the header takes the new wrap and the
        // new password unlocks offline from now on.
        if let Some((kdf, key)) = unlock_data(&vault, &header.email, &header.kdf) {
            header.kdf = kdf;
            header.protected_user_key = key;
        }
        if header != self.header {
            store.save_header(&header)?;
            self.header = header;
        }

        let keys = KeyChain::build(user_key, &vault.profile)?;
        let state = self.state_mut()?;
        let sealed = state.sealed.clone();
        let token = state.access_token.take();
        let next = Unlocked::new(keys, vault, id, sealed, token);
        let outcome = next.outcome(true);
        self.unlocked = Some(next);
        Ok(outcome)
    }

    /// The summaries of all usable items. `Locked` when locked.
    pub fn summaries(&self) -> Result<&[ItemSummary]> {
        Ok(&self.state()?.summaries)
    }

    /// How the stored items split up. `Locked` when locked.
    pub fn item_counts(&self) -> Result<ItemCounts> {
        let s = self.state()?;
        Ok(ItemCounts {
            stored: s.vault.ciphers.len() + s.vault.skipped_ciphers,
            trashed: s.vault.ciphers.iter().filter(|c| c.deleted).count(),
            usable: s.summaries.len(),
            skipped: s.skipped,
            failed_orgs: s.keys.failed_orgs().len(),
        })
    }

    /// The usage stats kept in the sealed state. `Locked` when locked.
    pub fn usage(&self) -> Result<&UsageStats> {
        Ok(&self.state()?.sealed.usage)
    }

    fn cipher_index(&self, item: ItemId) -> Result<usize> {
        let state = self.state()?;
        if item.account != self.header.account_id {
            return Err(Error::UnknownItem);
        }
        state
            .index
            .get(&item.cipher)
            .copied()
            .ok_or(Error::UnknownItem)
    }

    /// A grant counts only for this account and before it expires.
    fn valid_grant<'g>(&self, grant: Option<&'g RepromptGrant>) -> Option<&'g RepromptGrant> {
        let now = self.clock.now_unix();
        grant.filter(|g| g.is_valid_for(self.header.account_id, now))
    }

    /// Decrypts one field of one item, with the reprompt and hide-password rules. A grant of
    /// another account or an expired grant counts as none.
    pub fn reveal(
        &self,
        item: ItemId,
        field: FieldRef,
        purpose: RevealPurpose,
        grant: Option<&RepromptGrant>,
    ) -> Result<Zeroizing<String>> {
        let i = self.cipher_index(item)?;
        let state = self.state()?;
        decrypt::reveal(
            &state.vault.ciphers[i],
            &state.keys,
            field,
            purpose,
            self.valid_grant(grant),
        )
    }

    /// The current TOTP code and the seconds it stays valid. The seed is read through the
    /// fill path, so "hide password" does not block the code; reprompt still applies.
    pub fn totp(
        &self,
        item: ItemId,
        grant: Option<&RepromptGrant>,
        unix_time: u64,
    ) -> Result<(Zeroizing<String>, u64)> {
        let seed = self.reveal(item, FieldRef::Totp, RevealPurpose::Fill, grant)?;
        let spec = parse_totp(&seed)?;
        Ok((
            totp_code(&spec, unix_time),
            seconds_remaining(&spec, unix_time),
        ))
    }

    /// Checks the master password again (for reprompt items) and returns a grant for this
    /// account. The derived key unwraps the header's protected user key; the result is
    /// compared with the user key in memory in constant time.
    pub async fn verify_master_password(
        &self,
        password: Zeroizing<String>,
    ) -> Result<RepromptGrant> {
        self.state()?;
        let master_key =
            derive_master_key_async(password, self.header.email.clone(), self.header.kdf.clone())
                .await?;
        let candidate = master_key
            .decrypt_user_key(&self.header.protected_user_key)
            .map_err(wrong_key)?;
        self.verify_user_key(&candidate)
    }

    /// Checks a user key (the Touch ID path) against the one in memory, in constant time.
    pub fn verify_user_key(&self, key: &SymmetricKey) -> Result<RepromptGrant> {
        let state = self.state()?;
        let want = state.keys.user_key().to_bytes();
        let got = key.to_bytes();
        if !ct_eq(&want, &got) {
            return Err(Error::InvalidCredentials);
        }
        Ok(RepromptGrant::issue(
            self.header.account_id,
            self.clock.now_unix(),
        ))
    }

    /// Counts one use of `item` and writes it to the sealed state.
    pub fn record_use(&mut self, store: &AccountStore, item: ItemId, now: u64) -> Result<()> {
        self.cipher_index(item)?;
        let id = self.header.account_id;
        let state = self.state_mut()?;
        state.sealed.usage.record(item, now);
        store.save_state(id, &state.sealed, state.keys.user_key())?;
        state.sealed_dirty = false;
        Ok(())
    }

    /// Writes a sealed state that is not on disk yet (a rotated refresh token). Does
    /// nothing when clean or locked. The manager calls it before it drops the keys.
    pub fn flush(&mut self, store: &AccountStore) -> Result<()> {
        let id = self.header.account_id;
        if let Some(state) = self.unlocked.as_mut() {
            if state.sealed_dirty {
                store.save_state(id, &state.sealed, state.keys.user_key())?;
                state.sealed_dirty = false;
            }
        }
        Ok(())
    }

    /// The longest lock timeout the organization policies allow. `None` when locked or
    /// when no policy applies.
    pub fn policy_max_timeout(&self) -> Option<Duration> {
        self.unlocked
            .as_ref()
            .and_then(|s| max_vault_timeout(&s.vault.policies))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::environment::Environment;
    use crate::crypto::{derive_master_key, EncString};
    use crate::device::ClientId;
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicU64, Ordering};
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use url::Url;

    const PASSWORD: &str = "correct horse";
    const EMAIL: &str = "alice@example.test";
    const USER_ID: Uuid = Uuid::from_u128(0x1234);
    const PLAIN: Uuid = Uuid::from_u128(0xa1);
    const REPROMPT: Uuid = Uuid::from_u128(0xa2);
    const HIDDEN: Uuid = Uuid::from_u128(0xa3);
    const SECRET: &str = "S3cret-Pass!";
    const SEED: &str = "JBSWY3DPEHPK3PXP";

    fn kdf() -> Kdf {
        Kdf::Pbkdf2 { iterations: 1000 }
    }

    struct FakeClock(AtomicU64);

    impl Clock for FakeClock {
        fn now_unix(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    impl FakeClock {
        fn advance(&self, secs: u64) {
            self.0.fetch_add(secs, Ordering::SeqCst);
        }
    }

    struct Fixture {
        _dir: TempDir,
        store: AccountStore,
        user_key: SymmetricKey,
        protected: EncString,
        clock: Arc<FakeClock>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let store = AccountStore::open(dir.path().join("qv")).unwrap();
        let mk = derive_master_key(PASSWORD, EMAIL, &kdf()).unwrap();
        let user_key = SymmetricKey::generate();
        let protected = EncString::encrypt(&user_key.to_bytes(), &mk.stretch());
        Fixture {
            _dir: dir,
            store,
            user_key,
            protected,
            clock: Arc::new(FakeClock(AtomicU64::new(1_000_000))),
        }
    }

    fn e(k: &SymmetricKey, s: &str) -> String {
        EncString::encrypt(s.as_bytes(), k).to_string()
    }

    fn login(k: &SymmetricKey, id: Uuid, name: &str, extra: Value) -> Value {
        let mut v = json!({
            "id": id, "type": 1, "name": e(k, name), "revisionDate": "2026-01-01T00:00:00Z",
            "login": { "username": e(k, "alice"), "password": e(k, SECRET), "totp": e(k, SEED) },
        });
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    }

    fn sync_json(protected: &EncString, ciphers: Vec<Value>, policies: Value) -> String {
        json!({
            "profile": { "id": USER_ID, "email": EMAIL, "key": protected.to_string(), "organizations": [] },
            "ciphers": ciphers,
            "folders": [], "collections": [],
            "policies": policies,
        })
        .to_string()
    }

    fn base_ciphers(k: &SymmetricKey) -> Vec<Value> {
        vec![
            login(k, PLAIN, "Plain", json!({})),
            login(k, REPROMPT, "Reprompt", json!({ "reprompt": 1 })),
            login(k, HIDDEN, "Hidden", json!({ "viewPassword": false })),
            // A broken item: it is skipped, the rest still works.
            json!({ "id": Uuid::from_u128(0xbad), "type": 1, "name": "2.not|valid|enc" }),
        ]
    }

    fn header(f: &Fixture, region: Region) -> AccountHeader {
        AccountHeader {
            account_id: Uuid::new_v4(),
            user_id: USER_ID,
            region,
            email: EMAIL.to_string(),
            kdf: kdf(),
            protected_user_key: f.protected.clone(),
            client_id: ClientId::Cli,
            device_id: Uuid::new_v4(),
            last_sync_revision: Some(100),
        }
    }

    /// Writes an account to the store (no server) and returns it locked.
    fn seeded(f: &Fixture, region: Region) -> Account {
        let h = header(f, region);
        let sync = sync_json(&f.protected, base_ciphers(&f.user_key), json!([]));
        f.store
            .save_vault(h.account_id, &sync, &f.user_key)
            .unwrap();
        let sealed = SealedState {
            refresh_token: Zeroizing::new("rt-old".to_string()),
            usage: UsageStats::new(),
        };
        f.store
            .save_state(h.account_id, &sealed, &f.user_key)
            .unwrap();
        f.store.save_header(&h).unwrap();
        Account::locked(h).with_clock(f.clock.clone())
    }

    async fn unlocked(f: &Fixture, region: Region) -> Account {
        let mut a = seeded(f, region);
        a.unlock_with_password(&f.store, Zeroizing::new(PASSWORD.to_string()))
            .await
            .unwrap();
        a
    }

    fn item(a: &Account, cipher: Uuid) -> ItemId {
        ItemId {
            account: a.id(),
            cipher,
        }
    }

    fn token_json(access: &str, refresh: &str) -> String {
        json!({ "access_token": access, "refresh_token": refresh, "expires_in": 3600,
                "token_type": "Bearer" })
        .to_string()
    }

    /// A one-shot HTTP server: answers each connection with the next scripted response
    /// and returns the request lines and `Authorization` headers it saw.
    async fn serve(
        responses: Vec<(&'static str, String)>,
    ) -> (
        ApiClient,
        Url,
        tokio::task::JoinHandle<Vec<(String, String)>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let handle = tokio::spawn(async move {
            let mut seen = Vec::new();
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
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&buf).to_string();
                let line = text.lines().next().unwrap().to_string();
                let auth = text
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .starts_with("authorization:")
                            .then(|| l[14..].trim().to_string())
                    })
                    .unwrap_or_default();
                seen.push((line, auth));
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            seen
        });
        let client =
            ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap());
        (client, base, handle)
    }

    const REV: &str = "GET /api/accounts/revision-date HTTP/1.1";
    const SYNC: &str = "GET /api/sync?excludeDomains=true HTTP/1.1";
    const TOKEN: &str = "POST /identity/connect/token HTTP/1.1";

    fn lines(seen: &[(String, String)]) -> Vec<&str> {
        seen.iter().map(|(l, _)| l.as_str()).collect()
    }

    #[tokio::test]
    async fn locked_account_refuses_search_and_reveal() {
        let f = fixture();
        let mut a = seeded(&f, Region::Us);
        assert!(!a.is_unlocked());
        let id = item(&a, PLAIN);
        assert!(matches!(a.summaries(), Err(Error::Locked)));
        assert!(matches!(a.usage(), Err(Error::Locked)));
        assert!(matches!(
            a.reveal(id, FieldRef::Password, RevealPurpose::Copy, None),
            Err(Error::Locked)
        ));
        assert!(matches!(a.totp(id, None, 0), Err(Error::Locked)));
        assert!(matches!(a.export_user_key(), Err(Error::Locked)));
        assert!(matches!(a.verify_user_key(&f.user_key), Err(Error::Locked)));
        assert!(matches!(
            a.verify_master_password(Zeroizing::new(PASSWORD.into()))
                .await,
            Err(Error::Locked)
        ));
        assert!(matches!(a.record_use(&f.store, id, 1), Err(Error::Locked)));
        let client = ApiClient::new(Environment::from_region(&Region::Us).unwrap());
        assert!(matches!(
            a.sync(&f.store, &client).await,
            Err(Error::Locked)
        ));
        assert_eq!(a.policy_max_timeout(), None);
    }

    #[tokio::test]
    async fn unlock_with_wrong_password_is_invalid_credentials() {
        let f = fixture();
        let mut a = seeded(&f, Region::Us);
        let e = a
            .unlock_with_password(&f.store, Zeroizing::new("wrong".into()))
            .await
            .unwrap_err();
        assert!(matches!(e, Error::InvalidCredentials), "{e:?}");
        assert!(!a.is_unlocked());
        a.unlock_with_password(&f.store, Zeroizing::new(PASSWORD.into()))
            .await
            .unwrap();
        assert!(a.is_unlocked());
        let names: Vec<_> = a
            .summaries()
            .unwrap()
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(names, ["Plain", "Reprompt", "Hidden"]);
    }

    #[tokio::test]
    async fn lock_drops_keys_and_summaries() {
        let f = fixture();
        let mut a = unlocked(&f, Region::Us).await;
        assert_eq!(a.summaries().unwrap().len(), 3);
        a.lock();
        assert!(!a.is_unlocked());
        assert!(a.unlocked.is_none(), "nothing but the header may stay");
        assert!(matches!(a.summaries(), Err(Error::Locked)));
        assert!(matches!(a.export_user_key(), Err(Error::Locked)));
        assert_eq!(a.header().email, EMAIL);
        // Locking twice is fine.
        a.lock();
    }

    #[tokio::test]
    async fn unlock_with_user_key_roundtrip_via_export() {
        let f = fixture();
        let mut a = unlocked(&f, Region::Us).await;
        let before: Vec<_> = a.summaries().unwrap().iter().map(|s| s.id).collect();
        let exported = a.export_user_key().unwrap();
        assert_eq!(&exported[..], &f.user_key.to_bytes()[..]);
        a.lock();
        let e = a
            .unlock_with_user_key(&f.store, SymmetricKey::generate())
            .unwrap_err();
        assert!(matches!(e, Error::InvalidCredentials), "{e:?}");
        assert!(!a.is_unlocked());
        a.unlock_with_user_key(&f.store, SymmetricKey::from_bytes(&exported).unwrap())
            .unwrap();
        let after: Vec<_> = a.summaries().unwrap().iter().map(|s| s.id).collect();
        assert_eq!(before, after);
    }

    #[tokio::test]
    async fn reveal_and_totp_follow_item_rules() {
        let f = fixture();
        let a = unlocked(&f, Region::Us).await;
        let plain = item(&a, PLAIN);
        assert_eq!(
            &*a.reveal(plain, FieldRef::Password, RevealPurpose::Copy, None)
                .unwrap(),
            SECRET
        );
        let (code, left) = a.totp(plain, None, 59).unwrap();
        assert_eq!(&*code, "996554");
        assert_eq!(left, 1);
        // Hidden password: the seed cannot be shown, but the code is made.
        let hidden = item(&a, HIDDEN);
        for p in [RevealPurpose::Display, RevealPurpose::Copy] {
            assert!(matches!(
                a.reveal(hidden, FieldRef::Totp, p, None),
                Err(Error::PasswordHidden)
            ));
        }
        assert!(a.totp(hidden, None, 59).is_ok());
        // Reprompt applies to the code too.
        assert!(matches!(
            a.totp(item(&a, REPROMPT), None, 59),
            Err(Error::RepromptRequired)
        ));
        // Unknown items and items of another account.
        assert!(matches!(
            a.reveal(
                item(&a, Uuid::from_u128(0xbad)),
                FieldRef::Username,
                RevealPurpose::Copy,
                None
            ),
            Err(Error::UnknownItem)
        ));
        let other = ItemId {
            account: Uuid::new_v4(),
            cipher: PLAIN,
        };
        assert!(matches!(
            a.reveal(other, FieldRef::Username, RevealPurpose::Copy, None),
            Err(Error::UnknownItem)
        ));
    }

    #[tokio::test]
    async fn trashed_items_are_not_listed_or_revealed() {
        const TRASHED: Uuid = Uuid::from_u128(0xd1);
        let f = fixture();
        let a = seeded(&f, Region::Us);
        let mut ciphers = base_ciphers(&f.user_key);
        ciphers.push(login(
            &f.user_key,
            TRASHED,
            "Trashed",
            json!({ "deletedDate": "2026-02-01T00:00:00Z" }),
        ));
        let sync = sync_json(&f.protected, ciphers, json!([]));
        f.store.save_vault(a.id(), &sync, &f.user_key).unwrap();
        let mut a = a;
        a.unlock_with_password(&f.store, Zeroizing::new(PASSWORD.into()))
            .await
            .unwrap();
        let names: Vec<_> = a
            .summaries()
            .unwrap()
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(names, ["Plain", "Reprompt", "Hidden"]);
        let id = item(&a, TRASHED);
        for field in [FieldRef::Username, FieldRef::Password] {
            assert!(matches!(
                a.reveal(id, field, RevealPurpose::Copy, None),
                Err(Error::UnknownItem)
            ));
        }
        assert!(matches!(a.totp(id, None, 59), Err(Error::UnknownItem)));
    }

    #[tokio::test]
    async fn verify_master_password_grants_reprompt() {
        let f = fixture();
        let a = unlocked(&f, Region::Us).await;
        let id = item(&a, REPROMPT);
        let copy = |g| a.reveal(id, FieldRef::Password, RevealPurpose::Copy, g);
        assert!(matches!(copy(None), Err(Error::RepromptRequired)));
        assert!(matches!(
            a.verify_master_password(Zeroizing::new("wrong".into()))
                .await,
            Err(Error::InvalidCredentials)
        ));
        assert!(matches!(
            a.verify_user_key(&SymmetricKey::generate()),
            Err(Error::InvalidCredentials)
        ));
        let g = a
            .verify_master_password(Zeroizing::new(PASSWORD.into()))
            .await
            .unwrap();
        assert_eq!(&*copy(Some(&g)).unwrap(), SECRET);
        assert!(a.totp(id, Some(&g), 0).is_ok());
        let g2 = a.verify_user_key(&f.user_key).unwrap();
        assert!(copy(Some(&g2)).is_ok());
        // The grant expires after five minutes.
        f.clock.advance(5 * 60 - 1);
        assert!(copy(Some(&g)).is_ok());
        f.clock.advance(1);
        assert!(matches!(copy(Some(&g)), Err(Error::RepromptRequired)));
    }

    #[tokio::test]
    async fn grant_of_another_account_is_refused() {
        let f = fixture();
        let a = unlocked(&f, Region::Us).await;
        let b = unlocked(&f, Region::Eu).await;
        let grant_b = b
            .verify_master_password(Zeroizing::new(PASSWORD.into()))
            .await
            .unwrap();
        assert!(matches!(
            a.reveal(
                item(&a, REPROMPT),
                FieldRef::Password,
                RevealPurpose::Copy,
                Some(&grant_b)
            ),
            Err(Error::RepromptRequired)
        ));
        assert!(b
            .reveal(
                item(&b, REPROMPT),
                FieldRef::Password,
                RevealPurpose::Copy,
                Some(&grant_b)
            )
            .is_ok());
    }

    #[tokio::test]
    async fn record_use_is_sealed_and_survives_lock() {
        let f = fixture();
        let mut a = unlocked(&f, Region::Us).await;
        let id = item(&a, PLAIN);
        a.record_use(&f.store, id, 42).unwrap();
        a.record_use(&f.store, id, 50).unwrap();
        assert!(matches!(
            a.record_use(&f.store, item(&a, Uuid::from_u128(0xdead)), 1),
            Err(Error::UnknownItem)
        ));
        a.lock();
        a.unlock_with_user_key(&f.store, f.user_key.clone())
            .unwrap();
        let u = a.usage().unwrap().get(id).unwrap();
        assert_eq!((u.count, u.last_used_unix), (2, 50));
    }

    #[tokio::test]
    async fn create_from_login_writes_store_and_is_unlocked() {
        let f = fixture();
        let sync = sync_json(
            &f.protected,
            base_ciphers(&f.user_key),
            json!([
                { "id": Uuid::new_v4(), "organizationId": Uuid::new_v4(), "type": 9,
                  "enabled": true, "data": { "minutes": 20, "action": "lock" } }
            ]),
        );
        let (client, base, handle) = serve(vec![("200 OK", "100".into()), ("200 OK", sync)]).await;
        let device = DeviceIdentity::new_random(ClientId::Desktop);
        let mk = derive_master_key(PASSWORD, EMAIL, &kdf()).unwrap();
        let token = TokenResponse {
            access_token: Zeroizing::new("at-1".into()),
            refresh_token: Zeroizing::new("rt-1".into()),
            expires_in: 3600,
            key: None,
            private_key: None,
            kdf: None,
            two_factor_remember_token: None,
        };
        let a = Account::create_from_login(
            &f.store,
            &client,
            Region::SelfHosted(base),
            &device,
            EMAIL,
            kdf(),
            &mk,
            token,
        )
        .await
        .unwrap();
        let seen = handle.await.unwrap();
        assert_eq!(lines(&seen), [REV, SYNC]);
        assert!(seen.iter().all(|(_, auth)| auth == "Bearer at-1"));
        assert!(a.is_unlocked());
        assert_eq!(a.header().user_id, USER_ID);
        assert_eq!(a.header().device_id, device.id);
        assert_eq!(a.header().client_id, ClientId::Desktop);
        assert_eq!(a.header().last_sync_revision, Some(100));
        assert_eq!(a.summaries().unwrap().len(), 3);
        assert_eq!(a.policy_max_timeout(), Some(Duration::from_secs(20 * 60)));
        // The files are on disk: the account unlocks offline from the store alone.
        let listed = f.store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(&listed[0], a.header());
        let state = f.store.load_state(a.id(), &f.user_key).unwrap();
        assert_eq!(&*state.refresh_token, "rt-1");
        let mut again = Account::locked(listed[0].clone());
        again
            .unlock_with_password(&f.store, Zeroizing::new(PASSWORD.into()))
            .await
            .unwrap();
        assert_eq!(again.summaries().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn offline_unlock_refreshes_before_first_call() {
        let f = fixture();
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at-2", "rt-2")),
            ("200 OK", "100".into()),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let out = a.sync(&f.store, &client).await.unwrap();
        assert!(!out.changed);
        let seen = handle.await.unwrap();
        assert_eq!(lines(&seen), [TOKEN, REV]);
        assert_eq!(seen[1].1, "Bearer at-2");
        let state = f.store.load_state(a.id(), &f.user_key).unwrap();
        assert_eq!(&*state.refresh_token, "rt-2");
    }

    #[tokio::test]
    async fn unchanged_revision_skips_full_sync() {
        let f = fixture();
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at", "rt-old")),
            ("200 OK", "100".into()),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let out = a.sync(&f.store, &client).await.unwrap();
        assert_eq!(
            out,
            SyncOutcome {
                changed: false,
                items: 3,
                skipped: 1,
                failed_orgs: 0
            }
        );
        assert_eq!(lines(&handle.await.unwrap()), [TOKEN, REV]);
    }

    #[tokio::test]
    async fn expired_access_token_refreshes_once() {
        let f = fixture();
        let mut ciphers = base_ciphers(&f.user_key);
        ciphers.push(login(&f.user_key, Uuid::from_u128(0xa4), "New", json!({})));
        let sync = sync_json(&f.protected, ciphers, json!([]));
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at-1", "rt-1")),
            ("401 Unauthorized", String::new()),
            ("200 OK", token_json("at-2", "rt-2")),
            ("200 OK", "200".into()),
            ("200 OK", sync),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let out = a.sync(&f.store, &client).await.unwrap();
        let seen = handle.await.unwrap();
        assert_eq!(lines(&seen), [TOKEN, REV, TOKEN, REV, SYNC]);
        assert_eq!(seen[1].1, "Bearer at-1");
        assert_eq!(seen[3].1, "Bearer at-2");
        assert_eq!(seen[4].1, "Bearer at-2");
        assert_eq!(
            out,
            SyncOutcome {
                changed: true,
                items: 4,
                skipped: 1,
                failed_orgs: 0
            }
        );
        assert_eq!(a.header().last_sync_revision, Some(200));
        assert_eq!(f.store.list().unwrap()[0].last_sync_revision, Some(200));
        let state = f.store.load_state(a.id(), &f.user_key).unwrap();
        assert_eq!(&*state.refresh_token, "rt-2");
        // The new vault is what unlocks next time.
        a.lock();
        a.unlock_with_user_key(&f.store, f.user_key.clone())
            .unwrap();
        assert_eq!(a.summaries().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn second_401_after_refresh_is_session_expired() {
        let f = fixture();
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at-1", "rt-1")),
            ("401 Unauthorized", String::new()),
            ("200 OK", token_json("at-2", "rt-2")),
            ("401 Unauthorized", String::new()),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let e = a.sync(&f.store, &client).await.unwrap_err();
        assert!(matches!(e, Error::SessionExpired), "{e:?}");
        assert_eq!(lines(&handle.await.unwrap()), [TOKEN, REV, TOKEN, REV]);
        assert!(a.is_unlocked());
    }

    #[tokio::test]
    async fn refresh_failure_is_session_expired_and_vault_stays_open() {
        let f = fixture();
        for (status, body) in [
            ("400 Bad Request", r#"{"error":"invalid_grant"}"#),
            ("401 Unauthorized", ""),
        ] {
            let (client, base, handle) = serve(vec![(status, body.to_string())]).await;
            let mut a = unlocked(&f, Region::SelfHosted(base)).await;
            let e = a.sync(&f.store, &client).await.unwrap_err();
            assert!(matches!(e, Error::SessionExpired), "{status}: {e:?}");
            assert_eq!(lines(&handle.await.unwrap()), [TOKEN]);
            assert!(a.is_unlocked());
            assert_eq!(a.summaries().unwrap().len(), 3);
            let state = f.store.load_state(a.id(), &f.user_key).unwrap();
            assert_eq!(&*state.refresh_token, "rt-old");
        }
    }

    #[tokio::test]
    async fn network_error_keeps_old_data() {
        let f = fixture();
        // A port with nobody listening.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base: Url = format!("http://{}/", l.local_addr().unwrap())
            .parse()
            .unwrap();
        drop(l);
        let client =
            ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap());
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let e = a.sync(&f.store, &client).await.unwrap_err();
        assert!(matches!(e, Error::Network(_)), "{e:?}");
        assert!(a.is_unlocked());
        assert_eq!(a.summaries().unwrap().len(), 3);
        assert_eq!(a.header().last_sync_revision, Some(100));

        // A bad sync body keeps the old data as well.
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at", "rt")),
            ("200 OK", "300".into()),
            ("200 OK", "{}".into()),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        assert!(matches!(
            a.sync(&f.store, &client).await,
            Err(Error::Protocol(_))
        ));
        handle.await.unwrap();
        assert_eq!(a.summaries().unwrap().len(), 3);
        assert_eq!(a.header().last_sync_revision, Some(100));
    }

    #[tokio::test]
    async fn new_protected_key_from_server_updates_header() {
        let f = fixture();
        // The password changed on the server: same user key, new wrap.
        let new_pw = "battery staple";
        let new_mk = derive_master_key(new_pw, EMAIL, &kdf()).unwrap();
        let new_protected = EncString::encrypt(&f.user_key.to_bytes(), &new_mk.stretch());
        let sync = sync_json(&new_protected, base_ciphers(&f.user_key), json!([]));
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at", "rt")),
            ("200 OK", "300".into()),
            ("200 OK", sync),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        a.sync(&f.store, &client).await.unwrap();
        handle.await.unwrap();
        assert_eq!(a.header().protected_user_key, new_protected);
        assert_eq!(f.store.list().unwrap()[0].protected_user_key, new_protected);
        a.lock();
        assert!(matches!(
            a.unlock_with_password(&f.store, Zeroizing::new(PASSWORD.into()))
                .await,
            Err(Error::InvalidCredentials)
        ));
        a.unlock_with_password(&f.store, Zeroizing::new(new_pw.into()))
            .await
            .unwrap();
        assert!(a
            .verify_master_password(Zeroizing::new(new_pw.into()))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn rotated_user_key_is_key_rotated_and_keeps_cache() {
        let f = fixture();
        let other = SymmetricKey::generate();
        let mut v: Value =
            serde_json::from_str(&sync_json(&f.protected, base_ciphers(&other), json!([])))
                .unwrap();
        v["profile"]["privateKey"] = json!(e(&other, "not a real private key"));
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at", "rt")),
            ("200 OK", "300".into()),
            ("200 OK", v.to_string()),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let before = a.header().clone();
        assert!(matches!(
            a.sync(&f.store, &client).await,
            Err(Error::KeyRotated)
        ));
        handle.await.unwrap();
        assert_eq!(a.header(), &before);
        assert_eq!(a.summaries().unwrap().len(), 3);
        a.lock();
        a.unlock_with_user_key(&f.store, f.user_key.clone())
            .unwrap();
        assert_eq!(a.summaries().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn sync_takes_new_kdf_and_key_from_user_decryption() {
        let f = fixture();
        let new_pw = "battery staple";
        let new_kdf = Kdf::Pbkdf2 { iterations: 5000 };
        let new_mk = derive_master_key(new_pw, EMAIL, &new_kdf).unwrap();
        let new_protected = EncString::encrypt(&f.user_key.to_bytes(), &new_mk.stretch());
        let unlock = |salt: &str| {
            let mut v: Value = serde_json::from_str(&sync_json(
                &new_protected,
                base_ciphers(&f.user_key),
                json!([]),
            ))
            .unwrap();
            v["userDecryption"] = json!({ "masterPasswordUnlock": {
                "kdf": { "kdfType": 0, "iterations": 5000 },
                "masterKeyEncryptedUserKey": new_protected.to_string(), "salt": salt } });
            v.to_string()
        };

        // The salt is the email: the new KDF and key go into the header.
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at", "rt")),
            ("200 OK", "300".into()),
            ("200 OK", unlock("Alice@Example.test")),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        a.sync(&f.store, &client).await.unwrap();
        handle.await.unwrap();
        assert_eq!(a.header().kdf, new_kdf);
        assert_eq!(a.header().protected_user_key, new_protected);
        a.lock();
        a.unlock_with_password(&f.store, Zeroizing::new(new_pw.into()))
            .await
            .unwrap();

        // Another salt (the email changed on the server) is not supported: the header keeps
        // the unlock data it has, so the old password still opens the vault.
        let (client, base, handle) = serve(vec![
            ("200 OK", token_json("at", "rt")),
            ("200 OK", "300".into()),
            ("200 OK", unlock("bob@example.test")),
        ])
        .await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        a.sync(&f.store, &client).await.unwrap();
        handle.await.unwrap();
        assert_eq!(a.header().kdf, kdf());
        assert_eq!(a.header().protected_user_key, f.protected);
    }

    fn login_token(key: Option<EncString>) -> TokenResponse {
        TokenResponse {
            access_token: Zeroizing::new("at-new".into()),
            refresh_token: Zeroizing::new("rt-new".into()),
            expires_in: 3600,
            key,
            private_key: None,
            kdf: None,
            two_factor_remember_token: None,
        }
    }

    fn pw(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_string())
    }

    #[tokio::test]
    async fn resume_session_after_new_login() {
        let f = fixture();
        let new_pw = "battery staple";
        let new_mk = derive_master_key(new_pw, EMAIL, &kdf()).unwrap();
        let new_protected = EncString::encrypt(&f.user_key.to_bytes(), &new_mk.stretch());
        let mut a = seeded(&f, Region::Us);
        assert!(matches!(
            a.resume_session(
                &f.store,
                EMAIL,
                pw(new_pw),
                kdf(),
                login_token(Some(new_protected.clone()))
            )
            .await,
            Err(Error::Locked)
        ));
        a.unlock_with_password(&f.store, pw(PASSWORD))
            .await
            .unwrap();
        let before = a.header().clone();
        // The password opens the token's key, but it holds another user key: the user key
        // was rotated on the server (or the login is of another user). Refused, and told
        // apart from a wrong password.
        let other = EncString::encrypt(&SymmetricKey::generate().to_bytes(), &new_mk.stretch());
        assert!(matches!(
            a.resume_session(&f.store, EMAIL, pw(new_pw), kdf(), login_token(Some(other)))
                .await,
            Err(Error::KeyRotated)
        ));
        // A password that does not match the token key is refused.
        assert!(matches!(
            a.resume_session(
                &f.store,
                EMAIL,
                pw("wrong"),
                kdf(),
                login_token(Some(new_protected.clone()))
            )
            .await,
            Err(Error::InvalidCredentials)
        ));
        assert!(matches!(
            a.resume_session(&f.store, EMAIL, pw(new_pw), kdf(), login_token(None))
                .await,
            Err(Error::NoMasterPasswordKey)
        ));
        assert_eq!(a.header(), &before);
        assert_eq!(&f.store.list().unwrap()[0], &before);

        a.resume_session(
            &f.store,
            EMAIL,
            pw(new_pw),
            kdf(),
            login_token(Some(new_protected.clone())),
        )
        .await
        .unwrap();
        assert_eq!(a.header().protected_user_key, new_protected);
        assert_eq!(f.store.list().unwrap()[0].protected_user_key, new_protected);
        let state = f.store.load_state(a.id(), &f.user_key).unwrap();
        assert_eq!(&*state.refresh_token, "rt-new");

        // The next sync uses the new access token right away (no refresh).
        let (client, _base, handle) = serve(vec![("200 OK", "100".into())]).await;
        assert!(!a.sync(&f.store, &client).await.unwrap().changed);
        let seen = handle.await.unwrap();
        assert_eq!(seen[0], (REV.to_string(), "Bearer at-new".to_string()));
        a.lock();
        a.unlock_with_password(&f.store, pw(new_pw)).await.unwrap();
    }

    #[tokio::test]
    async fn resume_session_with_new_email_keeps_offline_unlock() {
        let f = fixture();
        // The email changed on the server: the key is re-wrapped with the new salt and KDF.
        let new_email = "Alice.New@Example.test";
        let new_kdf = Kdf::Pbkdf2 { iterations: 5000 };
        let new_mk = derive_master_key(PASSWORD, new_email, &new_kdf).unwrap();
        let new_protected = EncString::encrypt(&f.user_key.to_bytes(), &new_mk.stretch());
        let mut a = unlocked(&f, Region::Us).await;
        let before = a.header().clone();

        // The old email with the new wrap does not prove the triple: refused, no change.
        for email in [EMAIL, "someone.else@example.test"] {
            assert!(matches!(
                a.resume_session(
                    &f.store,
                    email,
                    pw(PASSWORD),
                    new_kdf.clone(),
                    login_token(Some(new_protected.clone()))
                )
                .await,
                Err(Error::InvalidCredentials)
            ));
            assert_eq!(a.header(), &before);
            assert_eq!(&f.store.list().unwrap()[0], &before);
        }

        a.resume_session(
            &f.store,
            new_email,
            pw(PASSWORD),
            new_kdf.clone(),
            login_token(Some(new_protected.clone())),
        )
        .await
        .unwrap();
        let h = f.store.list().unwrap().pop().unwrap();
        assert_eq!(h.email, "alice.new@example.test");
        assert_eq!(h.kdf, new_kdf);
        assert_eq!(h.protected_user_key, new_protected);
        assert!(a.verify_master_password(pw(PASSWORD)).await.is_ok());

        // Offline, from the stored header alone.
        let mut b = Account::locked(h);
        b.unlock_with_password(&f.store, pw(PASSWORD))
            .await
            .unwrap();
        assert!(b.verify_master_password(pw(PASSWORD)).await.is_ok());
    }

    #[tokio::test]
    async fn corrupt_vault_after_good_state_is_storage_error() {
        let f = fixture();
        let mut a = seeded(&f, Region::Us);
        // The vault file is sealed with another key: the state proves the user key, so the
        // vault MAC failure is corruption, not a wrong password.
        f.store
            .save_vault(a.id(), "{}", &SymmetricKey::generate())
            .unwrap();
        let e = a
            .unlock_with_password(&f.store, pw(PASSWORD))
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Storage("corrupt store data")), "{e:?}");
        let e = a
            .unlock_with_user_key(&f.store, f.user_key.clone())
            .unwrap_err();
        assert!(matches!(e, Error::Storage("corrupt store data")), "{e:?}");
        // A wrong key still fails on the first file: wrong credentials.
        let e = a
            .unlock_with_user_key(&f.store, SymmetricKey::generate())
            .unwrap_err();
        assert!(matches!(e, Error::InvalidCredentials), "{e:?}");
        assert!(!a.is_unlocked());
        // Not a MAC failure but a bad decode of the state: corrupt, not a wrong key.
        assert!(matches!(wrong_key(Error::Crypto("x")), Error::Storage(_)));
        assert!(matches!(
            wrong_key(Error::InvalidEncString("x")),
            Error::Storage(_)
        ));
        assert!(matches!(
            wrong_key(Error::MacMismatch),
            Error::InvalidCredentials
        ));
    }

    #[tokio::test]
    async fn failed_state_save_keeps_new_tokens_and_retries() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture();
        let (client, base, handle) = serve(vec![("200 OK", token_json("at-2", "rt-2"))]).await;
        let mut a = unlocked(&f, Region::SelfHosted(base)).await;
        let dir = f
            ._dir
            .path()
            .join("qv/accounts")
            .join(a.id().hyphenated().to_string());
        // Writes into the account folder fail (no write bit; still 0700-tight).
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let e = a.sync(&f.store, &client).await.unwrap_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(e, Error::Storage(_)), "{e:?}");
        assert_eq!(lines(&handle.await.unwrap()), [TOKEN]);
        assert!(a.is_unlocked());
        let on_disk = f.store.load_state(a.id(), &f.user_key).unwrap();
        assert_eq!(&*on_disk.refresh_token, "rt-old");

        // The next sync writes the new refresh token first and uses the new access token
        // from memory (no second refresh: the old refresh token may be rotated already).
        let (client, _base, handle) = serve(vec![("200 OK", "100".into())]).await;
        assert!(!a.sync(&f.store, &client).await.unwrap().changed);
        let seen = handle.await.unwrap();
        assert_eq!(seen, [(REV.to_string(), "Bearer at-2".to_string())]);
        let on_disk = f.store.load_state(a.id(), &f.user_key).unwrap();
        assert_eq!(&*on_disk.refresh_token, "rt-2");
    }

    /// An unlocked account whose rotated refresh token ("rt-2") is in memory only.
    async fn dirty_account(f: &Fixture) -> Account {
        use std::os::unix::fs::PermissionsExt;
        let (client, base, _h) = serve(vec![("200 OK", token_json("at-2", "rt-2"))]).await;
        let mut a = unlocked(f, Region::SelfHosted(base)).await;
        let dir = f
            ._dir
            .path()
            .join("qv/accounts")
            .join(a.id().hyphenated().to_string());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(a.sync(&f.store, &client).await.is_err());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        a
    }

    fn disk_token(f: &Fixture, id: Uuid) -> String {
        f.store
            .load_state(id, &f.user_key)
            .unwrap()
            .refresh_token
            .to_string()
    }

    #[tokio::test]
    async fn flush_writes_dirty_state_and_is_a_no_op_when_clean() {
        let f = fixture();
        let mut a = dirty_account(&f).await;
        assert_eq!(disk_token(&f, a.id()), "rt-old");
        a.flush(&f.store).unwrap();
        assert_eq!(disk_token(&f, a.id()), "rt-2");
        // Clean now: a second flush writes nothing (the sealed file stays byte-identical).
        let path = f
            ._dir
            .path()
            .join("qv/accounts")
            .join(a.id().hyphenated().to_string())
            .join("state.bin");
        let before = std::fs::read(&path).unwrap();
        a.flush(&f.store).unwrap();
        assert_eq!(before, std::fs::read(&path).unwrap());
        // A locked account is a no-op too.
        a.lock();
        a.flush(&f.store).unwrap();
        assert_eq!(before, std::fs::read(&path).unwrap());
    }

    #[tokio::test]
    async fn manager_lock_lock_all_and_tick_flush_dirty_state() {
        use crate::account::AccountManager;
        struct Shared(Arc<FakeClock>);
        impl Clock for Shared {
            fn now_unix(&self) -> u64 {
                self.0.now_unix()
            }
        }
        for how in ["lock", "lock_all", "tick"] {
            let f = fixture();
            // The manager loads the still empty store; the account is added afterwards.
            let store = AccountStore::open(f._dir.path().join("qv")).unwrap();
            let mut m = AccountManager::load(store, Box::new(Shared(f.clock.clone()))).unwrap();
            let a = dirty_account(&f).await;
            let id = a.id();
            m.add(a).await.unwrap();
            assert_eq!(disk_token(&f, id), "rt-old", "{how}");
            match how {
                "lock" => m.lock(id),
                "lock_all" => m.lock_all(),
                _ => {
                    f.clock.advance(15 * 60);
                    assert_eq!(m.tick(), vec![id]);
                }
            }
            assert!(!m.accounts()[0].unlocked, "{how}");
            assert_eq!(disk_token(&f, id), "rt-2", "{how}");
            // Re-unlock: the new token is what the sealed state holds.
            let acc = m.account_mut(id).unwrap();
            acc.unlock_with_user_key(&f.store, f.user_key.clone())
                .unwrap();
            assert_eq!(
                &*f.store.load_state(id, &f.user_key).unwrap().refresh_token,
                "rt-2"
            );
        }
    }

    #[test]
    fn debug_shows_no_secrets() {
        let f = fixture();
        let a = seeded(&f, Region::Us);
        let d = format!("{a:?}");
        assert!(!d.contains(EMAIL));
        assert!(d.contains("unlocked: false"));
    }

    #[test]
    fn ct_eq_compares_bytes() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
    }
}
