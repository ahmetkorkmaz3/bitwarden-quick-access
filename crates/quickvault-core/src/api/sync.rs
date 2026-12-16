//! `GET /sync` and the raw (still encrypted) vault models.

use serde::Deserialize;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::client::{map_error, ApiClient};
use super::client::{net_err, url_err};
use std::str::FromStr;

use super::identity::kdf_from_parts;
use crate::crypto::{EncString, Kdf};
use crate::{Error, Result};

#[derive(Debug, Clone, Deserialize)]
pub struct ProfileOrg {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "name", alias = "Name", default)]
    pub name: String,
    /// Organization key, type 4 (RSA) EncString. `None` when the server sent no key or one
    /// that does not parse: that org then fails on its own (see `KeyChain::build`).
    #[serde(
        rename = "key",
        alias = "Key",
        default,
        deserialize_with = "lenient_enc_string"
    )]
    pub key: Option<EncString>,
}

/// Reads an optional EncString; a value that does not parse becomes `None`.
fn lenient_enc_string<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<EncString>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| v.as_str().and_then(|s| s.parse().ok())))
}

/// Reads an optional UUID; a value that does not parse becomes `None`.
fn lenient_uuid<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Uuid>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| v.as_str().and_then(|s| s.parse().ok())))
}

/// Reads a flag; null or a value that is not a boolean becomes `false`.
fn lenient_bool<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| v.as_bool()).unwrap_or(false))
}

/// The account profile of a sync. `Debug` hides the email.
#[derive(Clone, Deserialize)]
#[serde(try_from = "RawProfile")]
pub struct Profile {
    pub id: Uuid,
    pub email: String,
    /// The user key, encrypted with the stretched master key. `None` for accounts without a
    /// master password (trusted device encryption, Key Connector).
    pub key: Option<EncString>,
    pub private_key: Option<EncString>,
    pub organizations: Vec<ProfileOrg>,
    /// Organization entries that did not parse at all (for example no valid id).
    pub skipped_orgs: usize,
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Profile")
            .field("id", &self.id)
            .field("organizations", &self.organizations.len())
            .field("skipped_orgs", &self.skipped_orgs)
            .finish_non_exhaustive()
    }
}

impl Profile {
    /// The protected user key from the profile, or `Error::NoMasterPasswordKey` when the
    /// account has none.
    pub fn protected_user_key(&self) -> Result<&EncString> {
        self.key.as_ref().ok_or(Error::NoMasterPasswordKey)
    }
}

#[derive(Deserialize)]
struct RawProfile {
    #[serde(rename = "id", alias = "Id")]
    id: Uuid,
    #[serde(rename = "email", alias = "Email")]
    email: String,
    #[serde(rename = "key", alias = "Key", default)]
    key: Option<String>,
    #[serde(
        rename = "privateKey",
        alias = "PrivateKey",
        default,
        deserialize_with = "lenient_enc_string"
    )]
    private_key: Option<EncString>,
    #[serde(rename = "organizations", alias = "Organizations", default)]
    organizations: Option<Vec<serde_json::Value>>,
}

impl TryFrom<RawProfile> for Profile {
    type Error = Error;

    /// Parses the orgs one by one, like the ciphers: one bad entry cannot fail the sync.
    /// A private key that does not parse becomes `None` (all orgs fail, the personal vault
    /// works). A user key that does not parse fails, and keeps `UnsupportedEncType`.
    fn try_from(r: RawProfile) -> Result<Profile> {
        let key = r.key.as_deref().map(str::parse::<EncString>).transpose()?;
        let raw_orgs = r.organizations.unwrap_or_default();
        let total = raw_orgs.len();
        let organizations: Vec<ProfileOrg> = raw_orgs
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        Ok(Profile {
            id: r.id,
            email: r.email,
            key,
            private_key: r.private_key,
            skipped_orgs: total - organizations.len(),
            organizations,
        })
    }
}

/// A cipher as the server sends it. Encrypted fields stay encrypted.
#[derive(Debug, Clone, Deserialize)]
pub struct CipherRaw {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "organizationId", alias = "OrganizationId", default)]
    pub organization_id: Option<Uuid>,
    #[serde(rename = "type", alias = "Type")]
    pub r#type: u8,
    #[serde(rename = "name", alias = "Name")]
    pub name: EncString,
    /// Item key (type 2), encrypted with the user or organization key.
    #[serde(rename = "key", alias = "Key", default)]
    pub key: Option<EncString>,
    /// Encrypted notes. `None` when absent or not parseable.
    #[serde(
        rename = "notes",
        alias = "Notes",
        default,
        deserialize_with = "lenient_enc_string"
    )]
    pub notes: Option<EncString>,
    /// `false` when absent, null or not a boolean.
    #[serde(
        rename = "favorite",
        alias = "Favorite",
        default,
        deserialize_with = "lenient_bool"
    )]
    pub favorite: bool,
    /// `None` when absent or not a valid UUID.
    #[serde(
        rename = "folderId",
        alias = "FolderId",
        default,
        deserialize_with = "lenient_uuid"
    )]
    pub folder_id: Option<Uuid>,
    #[serde(rename = "login", alias = "Login", default)]
    pub login: Option<serde_json::Value>,
    #[serde(rename = "card", alias = "Card", default)]
    pub card: Option<serde_json::Value>,
    #[serde(rename = "identity", alias = "Identity", default)]
    pub identity: Option<serde_json::Value>,
    #[serde(rename = "secureNote", alias = "SecureNote", default)]
    pub secure_note: Option<serde_json::Value>,
    #[serde(rename = "sshKey", alias = "SshKey", default)]
    pub ssh_key: Option<serde_json::Value>,
    #[serde(rename = "fields", alias = "Fields", default)]
    pub fields: Option<serde_json::Value>,
    /// 0 (no reprompt) when absent or null, 1 for any other value than 0. An odd value
    /// fails closed: the item asks for the master password.
    #[serde(
        rename = "reprompt",
        alias = "Reprompt",
        default,
        deserialize_with = "lenient_reprompt"
    )]
    pub reprompt: u8,
    /// `true` when absent or null, `false` for any value that is not a boolean (fails
    /// closed: the password is not shown).
    #[serde(
        rename = "viewPassword",
        alias = "ViewPassword",
        default = "default_true",
        deserialize_with = "lenient_view_password"
    )]
    pub view_password: bool,
    #[serde(rename = "revisionDate", alias = "RevisionDate", default)]
    pub revision_date: String,
    /// In the trash: the server sent a `deletedDate` that is not null (any value).
    #[serde(
        rename = "deletedDate",
        alias = "DeletedDate",
        default,
        deserialize_with = "present_not_null"
    )]
    pub deleted: bool,
}

fn default_true() -> bool {
    true
}

/// Null or absent is 0. The integer 0 is 0. Any other value is 1.
fn lenient_reprompt<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<u8, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match v {
        None => 0,
        Some(v) if v.as_u64() == Some(0) => 0,
        Some(_) => 1,
    })
}

/// Null or absent is `true`. A boolean is itself. Any other value is `false`.
fn lenient_view_password<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<bool, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match v {
        None => true,
        Some(v) => v.as_bool().unwrap_or(false),
    })
}

/// `true` for any value that is not null.
fn present_not_null<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.is_some())
}

#[derive(Debug, Clone, Deserialize)]
pub struct FolderRaw {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "name", alias = "Name")]
    pub name: EncString,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CollectionRaw {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "organizationId", alias = "OrganizationId")]
    pub organization_id: Uuid,
    #[serde(rename = "name", alias = "Name")]
    pub name: EncString,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PolicyRaw {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "organizationId", alias = "OrganizationId")]
    pub organization_id: Uuid,
    #[serde(rename = "type", alias = "Type")]
    pub r#type: u8,
    #[serde(rename = "enabled", alias = "Enabled", default)]
    pub enabled: bool,
    #[serde(rename = "data", alias = "Data", default)]
    pub data: Option<serde_json::Value>,
}

/// Sync answer. Ciphers that fail to parse are dropped and counted in `skipped_ciphers`,
/// so one bad entry cannot lock the user out of the whole vault.
#[derive(Debug, Clone)]
pub struct SyncResponse {
    pub profile: Profile,
    pub ciphers: Vec<CipherRaw>,
    pub folders: Vec<FolderRaw>,
    pub collections: Vec<CollectionRaw>,
    pub policies: Vec<PolicyRaw>,
    pub skipped_ciphers: usize,
    /// The current master-password unlock data, when the server sends it (`None` for older
    /// servers or a malformed value).
    pub master_password_unlock: Option<MasterPasswordUnlock>,
}

/// `userDecryption.masterPasswordUnlock` of the sync answer: what a master password needs
/// to open the user key. Bitwarden: `MasterPasswordUnlockResponseModel` and
/// `MasterPasswordUnlockKdfResponseModel` in bitwarden/server at
/// 1115778cd68190375a909d700483ba70c0d7e9bd
/// (`src/Core/KeyManagement/Models/Api/Response/`); Vaultwarden 1.37.5 sends the same
/// object (`sync` in `src/api/core/ciphers.rs`), with `masterKeyWrappedUserKey` as a
/// second name for the key.
#[derive(Clone, PartialEq, Eq)]
pub struct MasterPasswordUnlock {
    pub kdf: Kdf,
    pub protected_user_key: EncString,
    /// The KDF salt (the account email at the time the key was wrapped).
    pub salt: String,
}

impl std::fmt::Debug for MasterPasswordUnlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MasterPasswordUnlock")
            .field("kdf", &self.kdf)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct RawMasterPasswordUnlock {
    #[serde(rename = "kdf", alias = "Kdf")]
    kdf: RawUnlockKdf,
    #[serde(
        rename = "masterKeyEncryptedUserKey",
        alias = "MasterKeyEncryptedUserKey",
        alias = "masterKeyWrappedUserKey",
        alias = "MasterKeyWrappedUserKey"
    )]
    key: String,
    #[serde(rename = "salt", alias = "Salt")]
    salt: String,
}

#[derive(Deserialize)]
struct RawUnlockKdf {
    #[serde(rename = "kdfType", alias = "KdfType")]
    kdf_type: u8,
    #[serde(rename = "iterations", alias = "Iterations")]
    iterations: Option<u32>,
    #[serde(rename = "memory", alias = "Memory", default)]
    memory: Option<u32>,
    #[serde(rename = "parallelism", alias = "Parallelism", default)]
    parallelism: Option<u32>,
}

impl MasterPasswordUnlock {
    /// Reads `userDecryption.masterPasswordUnlock`. Anything missing or invalid is `None`.
    fn from_sync(user_decryption: Option<&serde_json::Value>) -> Option<MasterPasswordUnlock> {
        let v = user_decryption?;
        let v = v
            .get("masterPasswordUnlock")
            .or_else(|| v.get("MasterPasswordUnlock"))?;
        let raw: RawMasterPasswordUnlock = serde_json::from_value(v.clone()).ok()?;
        let kdf = kdf_from_parts(
            raw.kdf.kdf_type,
            raw.kdf.iterations,
            raw.kdf.memory,
            raw.kdf.parallelism,
        )
        .ok()?;
        Some(MasterPasswordUnlock {
            kdf,
            protected_user_key: EncString::from_str(&raw.key).ok()?,
            salt: raw.salt,
        })
    }
}

#[derive(Deserialize)]
struct RawSync {
    #[serde(rename = "profile", alias = "Profile")]
    profile: RawProfile,
    #[serde(rename = "ciphers", alias = "Ciphers", default)]
    ciphers: Vec<serde_json::Value>,
    #[serde(rename = "folders", alias = "Folders", default)]
    folders: Vec<FolderRaw>,
    #[serde(rename = "collections", alias = "Collections", default)]
    collections: Vec<CollectionRaw>,
    #[serde(rename = "policies", alias = "Policies", default)]
    policies: Vec<PolicyRaw>,
    #[serde(rename = "userDecryption", alias = "UserDecryption", default)]
    user_decryption: Option<serde_json::Value>,
}

impl SyncResponse {
    /// Parses a sync body. A bad profile fails; a bad cipher is skipped.
    /// Errors never contain vault content.
    pub fn from_json(text: &str) -> Result<SyncResponse> {
        let raw: RawSync =
            serde_json::from_str(text).map_err(|_| Error::Protocol("invalid sync response"))?;
        let total = raw.ciphers.len();
        let ciphers: Vec<CipherRaw> = raw
            .ciphers
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        Ok(SyncResponse {
            skipped_ciphers: total - ciphers.len(),
            profile: Profile::try_from(raw.profile)?,
            ciphers,
            folders: raw.folders,
            collections: raw.collections,
            policies: raw.policies,
            master_password_unlock: MasterPasswordUnlock::from_sync(raw.user_decryption.as_ref()),
        })
    }
}

impl ApiClient {
    /// `GET {api}accounts/revision-date`: the account revision date in milliseconds since
    /// the Unix epoch. It changes whenever the vault changes, so an equal value means a
    /// full sync is not needed.
    pub async fn revision_date(&self, access_token: &str) -> Result<i64> {
        let url = self
            .env
            .api
            .join("accounts/revision-date")
            .map_err(url_err)?;
        let resp = self
            .http
            .get(url)
            .bearer_auth(access_token)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(net_err)?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(net_err)?;
        if !(200..300).contains(&status) {
            return Err(map_error(status, &text, None));
        }
        parse_revision_date(&text)
    }

    /// `GET {api}sync?excludeDomains=true`. Returns the vault with fields still encrypted.
    pub async fn sync(&self, access_token: &str) -> Result<SyncResponse> {
        let text = self.sync_raw(access_token).await?;
        SyncResponse::from_json(&text)
    }

    /// Like `sync`, but returns the body text (for the encrypted on-disk cache).
    pub async fn sync_raw(&self, access_token: &str) -> Result<Zeroizing<String>> {
        let mut url = self.env.api.join("sync").map_err(url_err)?;
        url.set_query(Some("excludeDomains=true"));
        let resp = self
            .http
            .get(url)
            .bearer_auth(access_token)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(net_err)?;
        let status = resp.status().as_u16();
        let text = Zeroizing::new(resp.text().await.map_err(net_err)?);
        if !(200..300).contains(&status) {
            return Err(map_error(status, &text, None));
        }
        Ok(text)
    }
}

/// The body is a bare JSON number. A float (some servers) is cut to whole milliseconds.
fn parse_revision_date(text: &str) -> Result<i64> {
    const BAD: Error = Error::Protocol("invalid revision date");
    let v: serde_json::Value = serde_json::from_str(text.trim()).map_err(|_| BAD)?;
    v.as_i64()
        .or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))
        .ok_or(BAD)
}

#[cfg(test)]
mod tests {
    #[test]
    fn master_password_unlock_is_read_leniently() {
        let key = format!(
            "2.{}|{}|{}",
            "A".repeat(22) + "==",
            "AAAA",
            "A".repeat(43) + "="
        );
        let with = |ud: serde_json::Value| {
            serde_json::json!({
                "profile": { "id": UUID, "email": "a@b.c" },
                "userDecryption": ud,
            })
            .to_string()
        };
        // Bitwarden casing (camelCase JSON of `MasterPasswordUnlockResponseModel`).
        let s = SyncResponse::from_json(&with(serde_json::json!({ "masterPasswordUnlock": {
            "kdf": { "kdfType": 1, "iterations": 3, "memory": 64, "parallelism": 4 },
            "masterKeyEncryptedUserKey": key, "salt": "A@b.c" } })))
        .unwrap();
        let m = s.master_password_unlock.unwrap();
        assert_eq!(
            m.kdf,
            crate::crypto::Kdf::Argon2id {
                iterations: 3,
                memory_mib: 64,
                parallelism: 4
            }
        );
        assert_eq!(m.protected_user_key.to_string(), key);
        assert_eq!(m.salt, "A@b.c");
        // Vaultwarden also sends `masterKeyWrappedUserKey` and null Argon2 fields for PBKDF2.
        let s = SyncResponse::from_json(&with(serde_json::json!({ "masterPasswordUnlock": {
            "kdf": { "kdfType": 0, "iterations": 600000, "memory": null, "parallelism": null },
            "masterKeyWrappedUserKey": key, "salt": "a@b.c" } })))
        .unwrap();
        let m = s.master_password_unlock.unwrap();
        assert_eq!(m.kdf, crate::crypto::Kdf::Pbkdf2 { iterations: 600000 });
        // Missing, null or broken: `None`, and the sync still parses.
        for ud in [
            serde_json::Value::Null,
            serde_json::json!({ "masterPasswordUnlock": null }),
            serde_json::json!({ "masterPasswordUnlock": { "kdf": { "kdfType": 9 },
                "masterKeyEncryptedUserKey": key, "salt": "a@b.c" } }),
            serde_json::json!({ "masterPasswordUnlock": { "kdf": { "kdfType": 0, "iterations": 1 },
                "masterKeyEncryptedUserKey": "junk", "salt": "a@b.c" } }),
        ] {
            let s = SyncResponse::from_json(&with(ud.clone())).unwrap();
            assert!(s.master_password_unlock.is_none(), "{ud}");
        }
        let s = SyncResponse::from_json(&format!(
            r#"{{"profile":{{"id":"{UUID}","email":"a@b.c"}}}}"#
        ))
        .unwrap();
        assert!(s.master_password_unlock.is_none());
    }

    #[test]
    fn revision_date_parses_number_only() {
        assert_eq!(
            super::parse_revision_date("1734300000123").unwrap(),
            1734300000123
        );
        assert_eq!(super::parse_revision_date(" 17.9 ").unwrap(), 17);
        for bad in ["", "\"x\"", "null", "{}"] {
            assert!(matches!(
                super::parse_revision_date(bad),
                Err(crate::Error::Protocol(_))
            ));
        }
    }

    #[test]
    fn malformed_sync_is_protocol_error() {
        assert!(matches!(
            super::SyncResponse::from_json("{}"),
            Err(crate::Error::Protocol(_))
        ));
        assert!(matches!(
            super::SyncResponse::from_json("not json"),
            Err(crate::Error::Protocol(_))
        ));
    }

    use super::*;

    const UUID: &str = "11111111-2222-3333-4444-555555555555";

    fn enc() -> String {
        format!(
            "2.{}|{}|{}",
            "A".repeat(22) + "==",
            "AAAA",
            "A".repeat(43) + "="
        )
    }

    fn body(pascal: bool) -> String {
        let k = |s: &str| {
            if pascal {
                let mut c = s.chars();
                c.next().unwrap().to_uppercase().collect::<String>() + c.as_str()
            } else {
                s.to_string()
            }
        };
        format!(
            r#"{{"{profile}":{{"{id}":"{UUID}","{email}":"a@b.c","{key}":"{e}","{org}":[]}},
               "{ciphers}":[{{"{id}":"{UUID}","{ty}":1,"{name}":"{e}","unknownField":{{"x":1}}}}],
               "{domains}":null}}"#,
            profile = k("profile"),
            id = k("id"),
            email = k("email"),
            key = k("key"),
            org = k("organizations"),
            ciphers = k("ciphers"),
            ty = k("type"),
            name = k("name"),
            domains = k("domains"),
            e = enc(),
        )
    }

    #[test]
    fn parses_camel_and_pascal_case_and_ignores_unknown_fields() {
        for pascal in [false, true] {
            let s: SyncResponse = SyncResponse::from_json(&body(pascal)).unwrap();
            assert_eq!(s.profile.email, "a@b.c");
            assert!(s.profile.private_key.is_none());
            assert_eq!(s.ciphers.len(), 1);
            assert!(s.ciphers[0].view_password);
            assert!(s.folders.is_empty() && s.collections.is_empty() && s.policies.is_empty());
        }
    }

    #[test]
    fn bad_encstring_error_does_not_echo_value() {
        let bad = body(false).replace(&enc(), "SECRET-VALUE");
        let e = SyncResponse::from_json(&bad).unwrap_err();
        assert!(!e.to_string().contains("SECRET-VALUE"));
    }

    #[test]
    fn malformed_cipher_is_skipped_and_counted() {
        let good = body(false);
        // Insert a cipher with a bad name, a non-object and a good one.
        let bad = good.replace(
            r#""ciphers":["#,
            &format!(r#""ciphers":[{{"id":"{UUID}","type":1,"name":"SECRET-VALUE"}},42,"#),
        );
        let s = SyncResponse::from_json(&bad).unwrap();
        assert_eq!(s.ciphers.len(), 1);
        assert_eq!(s.skipped_ciphers, 2);
    }

    #[test]
    fn bad_profile_still_fails_sync() {
        let bad = body(false).replace(r#""email":"a@b.c","#, "");
        assert!(SyncResponse::from_json(&bad).is_err());
    }

    fn with_profile(profile: serde_json::Value) -> String {
        serde_json::json!({ "profile": profile, "ciphers": [] }).to_string()
    }

    #[test]
    fn null_or_missing_user_key_parses_and_reports_clear_error() {
        for key in [Some(serde_json::Value::Null), None] {
            let mut p = serde_json::json!({ "id": UUID, "email": "a@b.c", "organizations": [] });
            if let Some(k) = key {
                p["key"] = k;
            }
            let s = SyncResponse::from_json(&with_profile(p)).unwrap();
            assert!(s.profile.key.is_none());
            let e = s.profile.protected_user_key().unwrap_err();
            assert!(matches!(e, Error::NoMasterPasswordKey), "{e:?}");
            assert_eq!(
                e.to_string(),
                "account has no master-password key (TDE / Key Connector not supported)"
            );
        }
        let s = SyncResponse::from_json(&body(false)).unwrap();
        assert!(s.profile.protected_user_key().is_ok());
    }

    #[test]
    fn bad_org_entries_do_not_fail_sync() {
        let p = serde_json::json!({
            "id": UUID, "email": "a@b.c", "key": enc(),
            "organizations": [
                { "id": "aaaaaaaa-0000-0000-0000-000000000001", "name": "a", "key": null },
                { "id": "aaaaaaaa-0000-0000-0000-000000000002", "name": "b", "key": "SECRET-VALUE" },
                { "id": "aaaaaaaa-0000-0000-0000-000000000003", "key": format!("4.{}", "A".repeat(8)) },
                { "id": "not-a-uuid", "name": "d", "key": enc() },
                42,
            ],
        });
        let s = SyncResponse::from_json(&with_profile(p)).unwrap();
        let orgs = &s.profile.organizations;
        assert_eq!(orgs.len(), 3);
        assert!(orgs[0].key.is_none() && orgs[1].key.is_none() && orgs[2].key.is_some());
        assert_eq!(s.profile.skipped_orgs, 2);
    }

    #[test]
    fn odd_favorite_value_keeps_cipher() {
        let cases = [
            (serde_json::Value::Null, false),
            (serde_json::json!("yes"), false),
            (serde_json::json!(1), false),
            (serde_json::json!({}), false),
            (serde_json::json!(true), true),
            (serde_json::json!(false), false),
        ];
        for (fav, want) in cases {
            let c = serde_json::json!({ "id": UUID, "type": 1, "name": enc(), "favorite": fav });
            let s = serde_json::json!({
                "profile": { "id": UUID, "email": "a@b.c", "key": enc() },
                "ciphers": [c],
            });
            let s = SyncResponse::from_json(&s.to_string()).unwrap();
            assert_eq!(s.skipped_ciphers, 0, "{fav}");
            assert_eq!(s.ciphers[0].favorite, want, "{fav}");
        }
    }

    fn one_cipher(extra: serde_json::Value) -> Result<SyncResponse> {
        let mut c = serde_json::json!({ "id": UUID, "type": 1, "name": enc() });
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        let s = serde_json::json!({
            "profile": { "id": UUID, "email": "a@b.c", "key": enc() },
            "ciphers": [c],
        });
        SyncResponse::from_json(&s.to_string())
    }

    #[test]
    fn odd_reprompt_value_keeps_cipher_and_fails_closed() {
        let absent = one_cipher(serde_json::json!({})).unwrap();
        assert_eq!(absent.ciphers[0].reprompt, 0);
        let cases = [
            (serde_json::Value::Null, 0),
            (serde_json::json!(0), 0),
            (serde_json::json!(1), 1),
            (serde_json::json!(2), 1),
            (serde_json::json!(300), 1),
            (serde_json::json!(-1), 1),
            (serde_json::json!(0.5), 1),
            (serde_json::json!("0"), 1),
            (serde_json::json!("yes"), 1),
            (serde_json::json!(true), 1),
            (serde_json::json!({}), 1),
            (serde_json::json!([]), 1),
        ];
        for (v, want) in cases {
            let s = one_cipher(serde_json::json!({ "reprompt": v })).unwrap();
            assert_eq!(s.skipped_ciphers, 0, "{v}");
            assert_eq!(s.ciphers[0].reprompt, want, "{v}");
        }
    }

    #[test]
    fn odd_view_password_value_keeps_cipher_and_fails_closed() {
        let absent = one_cipher(serde_json::json!({})).unwrap();
        assert!(absent.ciphers[0].view_password);
        let cases = [
            (serde_json::Value::Null, true),
            (serde_json::json!(true), true),
            (serde_json::json!(false), false),
            (serde_json::json!(1), false),
            (serde_json::json!("true"), false),
            (serde_json::json!({}), false),
        ];
        for (v, want) in cases {
            let s = one_cipher(serde_json::json!({ "viewPassword": v })).unwrap();
            assert_eq!(s.skipped_ciphers, 0, "{v}");
            assert_eq!(s.ciphers[0].view_password, want, "{v}");
        }
    }

    #[test]
    fn deleted_date_marks_cipher_as_trashed() {
        let absent = one_cipher(serde_json::json!({})).unwrap();
        assert!(!absent.ciphers[0].deleted);
        let cases = [
            (serde_json::Value::Null, false),
            (serde_json::json!("2026-01-01T00:00:00Z"), true),
            (serde_json::json!("not a date"), true),
            (serde_json::json!(0), true),
            (serde_json::json!({}), true),
        ];
        for (v, want) in cases {
            let s = one_cipher(serde_json::json!({ "deletedDate": v })).unwrap();
            assert_eq!(s.skipped_ciphers, 0, "{v}");
            assert_eq!(s.ciphers[0].deleted, want, "{v}");
        }
        let s = one_cipher(serde_json::json!({ "DeletedDate": "2026-01-01T00:00:00Z" })).unwrap();
        assert!(s.ciphers[0].deleted);
    }

    #[test]
    fn profile_debug_hides_email() {
        let s = SyncResponse::from_json(&body(false)).unwrap();
        assert!(!format!("{:?}", s.profile).contains("a@b.c"));
        assert!(!format!("{s:?}").contains("a@b.c"));
    }

    #[test]
    fn cose_user_key_reports_unsupported_type_and_cose_private_key_only_fails_orgs() {
        let p = serde_json::json!({ "id": UUID, "email": "a@b.c", "key": "7.AAAA" });
        let e = SyncResponse::from_json(&with_profile(p)).unwrap_err();
        assert!(matches!(e, Error::UnsupportedEncType(7)), "{e:?}");
        let p = serde_json::json!({ "id": UUID, "email": "a@b.c", "key": enc(), "privateKey": "7.AAAA" });
        let s = SyncResponse::from_json(&with_profile(p)).unwrap();
        assert!(s.profile.private_key.is_none());
    }
}
