use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::files::{ensure_dir, tighten, write_atomic};
use crate::api::environment::Region;
use crate::crypto::kdf::Kdf;
use crate::crypto::{EncString, SymmetricKey};
use crate::device::ClientId;
use crate::vault::search::UsageStats;
use crate::{Error, Result};

const STORE_VERSION: u32 = 1;
const HEADER_FILE: &str = "header.json";
const STATE_FILE: &str = "state.bin";
const VAULT_FILE: &str = "vault.bin";

/// Plaintext per-account header. It is the one unencrypted file; it holds no vault secrets.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountHeader {
    pub account_id: Uuid,
    pub user_id: Uuid,
    pub region: Region,
    pub email: String,
    pub kdf: Kdf,
    #[serde(with = "enc_string_text")]
    pub protected_user_key: EncString,
    pub client_id: ClientId,
    pub device_id: Uuid,
    pub last_sync_revision: Option<i64>,
}

impl fmt::Debug for AccountHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountHeader")
            .field("account_id", &self.account_id)
            .field("user_id", &self.user_id)
            .field("region", &self.region)
            .field("email", &"<hidden>")
            .field("kdf", &self.kdf)
            .field("client_id", &self.client_id)
            .field("device_id", &self.device_id)
            .field("last_sync_revision", &self.last_sync_revision)
            .finish_non_exhaustive()
    }
}

/// Secret per-account state, stored encrypted with the user key.
#[derive(Clone, Serialize, Deserialize)]
pub struct SealedState {
    pub refresh_token: Zeroizing<String>,
    pub usage: UsageStats,
}

impl fmt::Debug for SealedState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedState")
            .field("refresh_token", &"<hidden>")
            .field("usage", &self.usage)
            .finish()
    }
}

mod enc_string_text {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(e: &EncString, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(e)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<EncString, D::Error> {
        EncString::deserialize(d)
    }
}

#[derive(Serialize)]
struct Versioned<'a, T: Serialize> {
    version: u32,
    #[serde(flatten)]
    body: &'a T,
}

#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

#[derive(Serialize)]
struct VaultOut<'a> {
    sync: &'a str,
}

#[derive(Deserialize)]
struct VaultIn {
    sync: Zeroizing<String>,
}

fn to_json<T: Serialize>(body: &T) -> Result<Zeroizing<Vec<u8>>> {
    serde_json::to_vec(&Versioned {
        version: STORE_VERSION,
        body,
    })
    .map(Zeroizing::new)
    .map_err(|_| Error::Storage("cannot encode store data"))
}

/// Checks the `version` field first so a newer format is never misparsed, then parses `T`.
fn from_json<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T> {
    let v: VersionOnly =
        serde_json::from_slice(bytes).map_err(|_| Error::Storage("corrupt store data"))?;
    if v.version != STORE_VERSION {
        return Err(Error::Storage("unsupported store version"));
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Storage("corrupt store data"))
}

fn seal(plain: &[u8], key: &SymmetricKey) -> String {
    EncString::encrypt(plain, key).to_string()
}

fn unseal(path: &Path, key: &SymmetricKey) -> Result<Zeroizing<Vec<u8>>> {
    let text = fs::read_to_string(path).map_err(|_| Error::Storage("cannot read file"))?;
    let enc = EncString::from_str(text.trim()).map_err(|_| Error::Storage("corrupt store data"))?;
    enc.decrypt(key)
}

/// Encrypted per-account store under a caller-supplied root directory.
#[derive(Debug)]
pub struct AccountStore {
    root: PathBuf,
}

impl AccountStore {
    /// Creates the root (0700) or tightens loose permissions of the existing tree.
    pub fn open(root: PathBuf) -> Result<AccountStore> {
        ensure_dir(&root)?;
        let accounts = root.join("accounts");
        ensure_dir(&accounts)?;
        if let Ok(rd) = fs::read_dir(&accounts) {
            for e in rd.flatten() {
                let dir = e.path();
                let Ok(m) = fs::symlink_metadata(&dir) else {
                    continue;
                };
                if !m.is_dir() {
                    continue;
                }
                tighten(&dir, &m, 0o700)?;
                for name in [HEADER_FILE, STATE_FILE, VAULT_FILE] {
                    let f = dir.join(name);
                    if let Ok(fm) = fs::symlink_metadata(&f) {
                        if fm.is_file() {
                            tighten(&f, &fm, 0o600)?;
                        }
                    }
                }
            }
        }
        Ok(AccountStore { root })
    }

    fn accounts_dir(&self) -> PathBuf {
        self.root.join("accounts")
    }

    fn account_dir(&self, id: Uuid) -> PathBuf {
        self.accounts_dir().join(id.hyphenated().to_string())
    }

    fn prepared_dir(&self, id: Uuid) -> Result<PathBuf> {
        ensure_dir(&self.accounts_dir())?;
        let d = self.account_dir(id);
        ensure_dir(&d)?;
        Ok(d)
    }

    pub fn list(&self) -> Result<Vec<AccountHeader>> {
        let rd = match fs::read_dir(self.accounts_dir()) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(Error::Storage("cannot read accounts directory")),
        };
        let mut out = Vec::new();
        for e in rd.flatten() {
            let dir = e.path();
            match fs::symlink_metadata(&dir) {
                Ok(m) if m.is_dir() => {}
                _ => continue,
            }
            let Ok(bytes) = fs::read(dir.join(HEADER_FILE)) else {
                continue;
            };
            let Ok(h) = from_json::<AccountHeader>(&bytes) else {
                continue;
            };
            if dir.file_name().and_then(|n| n.to_str())
                != Some(h.account_id.hyphenated().to_string().as_str())
            {
                continue;
            }
            out.push(h);
        }
        out.sort_by_key(|h| h.account_id);
        Ok(out)
    }

    pub fn save_header(&self, h: &AccountHeader) -> Result<()> {
        let dir = self.prepared_dir(h.account_id)?;
        let json = to_json(h)?;
        write_atomic(&dir.join(HEADER_FILE), &json)
    }

    pub fn save_state(&self, id: Uuid, s: &SealedState, key: &SymmetricKey) -> Result<()> {
        let dir = self.prepared_dir(id)?;
        let json = to_json(s)?;
        write_atomic(&dir.join(STATE_FILE), seal(&json, key).as_bytes())
    }

    pub fn load_state(&self, id: Uuid, key: &SymmetricKey) -> Result<SealedState> {
        let plain = unseal(&self.account_dir(id).join(STATE_FILE), key)?;
        from_json(&plain)
    }

    pub fn save_vault(&self, id: Uuid, sync_json: &str, key: &SymmetricKey) -> Result<()> {
        let dir = self.prepared_dir(id)?;
        let json = to_json(&VaultOut { sync: sync_json })?;
        write_atomic(&dir.join(VAULT_FILE), seal(&json, key).as_bytes())
    }

    pub fn load_vault(&self, id: Uuid, key: &SymmetricKey) -> Result<Zeroizing<String>> {
        let plain = unseal(&self.account_dir(id).join(VAULT_FILE), key)?;
        let v: VaultIn = from_json(&plain)?;
        Ok(v.sync)
    }

    /// Deletes the account directory. Refuses a symlink or a path that resolves outside
    /// `<root>/accounts/`. A missing directory is not an error.
    pub fn remove(&self, id: Uuid) -> Result<()> {
        let dir = self.account_dir(id);
        let meta = match fs::symlink_metadata(&dir) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(Error::Storage("cannot read account directory")),
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(Error::Storage("refusing to remove unsafe path"));
        }
        let accounts = fs::canonicalize(self.accounts_dir())
            .map_err(|_| Error::Storage("cannot resolve accounts directory"))?;
        let real = fs::canonicalize(&dir)
            .map_err(|_| Error::Storage("cannot resolve account directory"))?;
        if real.parent() != Some(accounts.as_path()) {
            return Err(Error::Storage("refusing to remove unsafe path"));
        }
        fs::remove_dir_all(&real).map_err(|_| Error::Storage("cannot remove account directory"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use tempfile::TempDir;

    fn header(email: &str) -> AccountHeader {
        let key = SymmetricKey::generate();
        AccountHeader {
            account_id: Uuid::new_v4(),
            user_id: Uuid::new_v4(),
            region: Region::SelfHosted("http://127.0.0.1:8099/".parse().unwrap()),
            email: email.into(),
            kdf: Kdf::Argon2id {
                iterations: 3,
                memory_mib: 64,
                parallelism: 4,
            },
            protected_user_key: EncString::encrypt(b"k", &key),
            client_id: ClientId::Desktop,
            device_id: Uuid::new_v4(),
            last_sync_revision: Some(42),
        }
    }

    fn store() -> (TempDir, AccountStore) {
        let t = TempDir::new().unwrap();
        let s = AccountStore::open(t.path().join("qv")).unwrap();
        (t, s)
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn header_roundtrip() {
        let (_t, s) = store();
        let h = header("a@example.com");
        s.save_header(&h).unwrap();
        assert_eq!(s.list().unwrap(), vec![h.clone()]);
        let raw = fs::read_to_string(s.account_dir(h.account_id).join(HEADER_FILE)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(
            v["region"],
            serde_json::json!({"kind":"self_hosted","url":"http://127.0.0.1:8099/"})
        );
        assert_eq!(
            v["kdf"],
            serde_json::json!({"kind":"argon2id","iterations":3,"memory_mib":64,"parallelism":4})
        );
        assert_eq!(v["client_id"], "desktop");
        assert!(v["protected_user_key"].as_str().unwrap().starts_with("2."));
        let pb = serde_json::to_value(Kdf::Pbkdf2 { iterations: 600000 }).unwrap();
        assert_eq!(pb, serde_json::json!({"kind":"pbkdf2","iterations":600000}));
        assert_eq!(
            serde_json::to_value(Region::Eu).unwrap(),
            serde_json::json!({"kind":"eu"})
        );
    }

    #[test]
    fn unknown_version_is_rejected() {
        let (_t, s) = store();
        let h = header("a@example.com");
        s.save_header(&h).unwrap();
        let p = s.account_dir(h.account_id).join(HEADER_FILE);
        let raw = fs::read_to_string(&p)
            .unwrap()
            .replace("\"version\":1", "\"version\":2");
        assert!(matches!(
            from_json::<AccountHeader>(raw.as_bytes()),
            Err(Error::Storage("unsupported store version"))
        ));
        let key = SymmetricKey::generate();
        let id = Uuid::new_v4();
        let bad = seal(br#"{"version":2,"sync":"x"}"#, &key);
        let d = s.prepared_dir(id).unwrap();
        write_atomic(&d.join(VAULT_FILE), bad.as_bytes()).unwrap();
        assert!(matches!(
            s.load_vault(id, &key),
            Err(Error::Storage("unsupported store version"))
        ));
    }

    #[test]
    fn state_and_vault_roundtrip_with_key() {
        let (_t, s) = store();
        let key = SymmetricKey::generate();
        let id = Uuid::new_v4();
        let st = SealedState {
            refresh_token: Zeroizing::new("refresh-secret".into()),
            usage: UsageStats::new(),
        };
        s.save_state(id, &st, &key).unwrap();
        let back = s.load_state(id, &key).unwrap();
        assert_eq!(*back.refresh_token, "refresh-secret");
        assert_eq!(back.usage, st.usage);
        s.save_vault(id, r#"{"ciphers":[]}"#, &key).unwrap();
        assert_eq!(&*s.load_vault(id, &key).unwrap(), r#"{"ciphers":[]}"#);
        let dbg = format!("{st:?}");
        assert!(!dbg.contains("refresh-secret"));
    }

    #[test]
    fn wrong_key_fails_with_mac_mismatch() {
        let (_t, s) = store();
        let id = Uuid::new_v4();
        let st = SealedState {
            refresh_token: Zeroizing::new("t".into()),
            usage: UsageStats::new(),
        };
        s.save_state(id, &st, &SymmetricKey::generate()).unwrap();
        s.save_vault(id, "{}", &SymmetricKey::generate()).unwrap();
        let other = SymmetricKey::generate();
        assert!(matches!(s.load_state(id, &other), Err(Error::MacMismatch)));
        assert!(matches!(s.load_vault(id, &other), Err(Error::MacMismatch)));
    }

    #[test]
    fn files_are_0600_and_dirs_0700() {
        let (_t, s) = store();
        let h = header("a@example.com");
        let key = SymmetricKey::generate();
        s.save_header(&h).unwrap();
        s.save_vault(h.account_id, "{}", &key).unwrap();
        let st = SealedState {
            refresh_token: Zeroizing::new("t".into()),
            usage: UsageStats::new(),
        };
        s.save_state(h.account_id, &st, &key).unwrap();
        let d = s.account_dir(h.account_id);
        assert_eq!(mode(&s.root), 0o700);
        assert_eq!(mode(&s.accounts_dir()), 0o700);
        assert_eq!(mode(&d), 0o700);
        for f in [HEADER_FILE, STATE_FILE, VAULT_FILE] {
            assert_eq!(mode(&d.join(f)), 0o600, "{f}");
        }
    }

    #[test]
    fn existing_loose_permissions_are_tightened() {
        let t = TempDir::new().unwrap();
        let root = t.path().join("qv");
        let s = AccountStore::open(root.clone()).unwrap();
        let h = header("a@example.com");
        s.save_header(&h).unwrap();
        let d = s.account_dir(h.account_id);
        let hf = d.join(HEADER_FILE);
        for (p, m) in [
            (&root, 0o755),
            (&s.accounts_dir(), 0o755),
            (&d, 0o755),
            (&hf, 0o644),
        ] {
            fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        }
        let s = AccountStore::open(root.clone()).unwrap();
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(&s.accounts_dir()), 0o700);
        assert_eq!(mode(&d), 0o700);
        assert_eq!(mode(&hf), 0o600);
    }

    #[test]
    fn interrupted_write_keeps_previous_file() {
        let (_t, s) = store();
        let key = SymmetricKey::generate();
        let id = Uuid::new_v4();
        s.save_vault(id, "old", &key).unwrap();
        let d = s.account_dir(id);
        let stale = d.join(".vault.bin.tmp-deadbeef");
        fs::write(&stale, b"half writ").unwrap();
        // A crash leftover: older than the stale-temp age.
        fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
            .unwrap();
        assert_eq!(&*s.load_vault(id, &key).unwrap(), "old");
        s.save_vault(id, "new", &key).unwrap();
        assert!(!stale.exists());
        assert_eq!(&*s.load_vault(id, &key).unwrap(), "new");
        let leftovers: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn vault_file_contains_no_plaintext_email() {
        let (_t, s) = store();
        let key = SymmetricKey::generate();
        let id = Uuid::new_v4();
        s.save_vault(id, r#"{"profile":{"email":"alice@example.com"}}"#, &key)
            .unwrap();
        s.save_state(
            id,
            &SealedState {
                refresh_token: Zeroizing::new("alice@example.com".into()),
                usage: UsageStats::new(),
            },
            &key,
        )
        .unwrap();
        for f in [VAULT_FILE, STATE_FILE] {
            let bytes = fs::read(s.account_dir(id).join(f)).unwrap();
            assert!(!bytes.windows(17).any(|w| w == b"alice@example.com"));
        }
    }

    #[test]
    fn header_debug_hides_email() {
        let h = header("secret.person@example.com");
        assert!(!format!("{h:?}").contains("secret.person"));
    }

    #[test]
    fn corrupt_header_is_skipped_in_list() {
        let (_t, s) = store();
        let good = header("good@example.com");
        let bad = header("bad@example.com");
        s.save_header(&good).unwrap();
        s.save_header(&bad).unwrap();
        fs::write(
            s.account_dir(bad.account_id).join(HEADER_FILE),
            b"{not json",
        )
        .unwrap();
        assert_eq!(s.list().unwrap(), vec![good]);
    }

    #[test]
    fn remove_deletes_account_folder() {
        let (_t, s) = store();
        let h = header("a@example.com");
        s.save_header(&h).unwrap();
        s.remove(h.account_id).unwrap();
        assert!(!s.account_dir(h.account_id).exists());
        assert!(s.list().unwrap().is_empty());
        s.remove(h.account_id).unwrap();
    }

    #[test]
    fn remove_refuses_symlink_escape() {
        let (t, s) = store();
        let outside = t.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), b"x").unwrap();
        let id = Uuid::new_v4();
        symlink(&outside, s.account_dir(id)).unwrap();
        assert!(matches!(s.remove(id), Err(Error::Storage(_))));
        assert!(outside.join("keep").exists());
    }

    #[test]
    fn io_errors_carry_no_path() {
        let (_t, s) = store();
        let key = SymmetricKey::generate();
        let e = s.load_vault(Uuid::new_v4(), &key).unwrap_err();
        assert!(matches!(e, Error::Storage(_)));
        assert!(!format!("{e} {e:?}").contains("qv"));
    }
}
