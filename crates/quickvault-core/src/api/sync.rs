//! `GET /sync` and the raw (still encrypted) vault models.

use serde::Deserialize;
use uuid::Uuid;

use super::client::{map_error, ApiClient};
use super::client::{net_err, url_err};
use crate::crypto::EncString;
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
    #[serde(rename = "reprompt", alias = "Reprompt", default)]
    pub reprompt: u8,
    #[serde(
        rename = "viewPassword",
        alias = "ViewPassword",
        default = "default_true"
    )]
    pub view_password: bool,
    #[serde(rename = "revisionDate", alias = "RevisionDate", default)]
    pub revision_date: String,
}

fn default_true() -> bool {
    true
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
        })
    }
}

impl ApiClient {
    /// `GET {api}sync?excludeDomains=true`. Returns the vault with fields still encrypted.
    pub async fn sync(&self, access_token: &str) -> Result<SyncResponse> {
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
        let text = resp.text().await.map_err(net_err)?;
        if !(200..300).contains(&status) {
            return Err(map_error(status, &text, None));
        }
        SyncResponse::from_json(&text)
    }
}

#[cfg(test)]
mod tests {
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
