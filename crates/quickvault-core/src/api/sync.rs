//! `GET /sync` and the raw (still encrypted) vault models.

use serde::Deserialize;
use uuid::Uuid;

use super::client::{map_error, ApiClient};
use super::identity::{net_err, url_err};
use crate::crypto::EncString;
use crate::{Error, Result};

#[derive(Debug, Clone, Deserialize)]
pub struct ProfileOrg {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "name", alias = "Name")]
    pub name: String,
    /// Organization key, type 4 (RSA) EncString.
    #[serde(rename = "key", alias = "Key")]
    pub key: EncString,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Profile {
    #[serde(rename = "id", alias = "Id")]
    pub id: Uuid,
    #[serde(rename = "email", alias = "Email")]
    pub email: String,
    #[serde(rename = "key", alias = "Key")]
    pub key: EncString,
    #[serde(rename = "privateKey", alias = "PrivateKey", default)]
    pub private_key: Option<EncString>,
    #[serde(rename = "organizations", alias = "Organizations", default)]
    pub organizations: Vec<ProfileOrg>,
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
    profile: Profile,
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
            serde_json::from_str(text).map_err(|_| Error::Crypto("invalid sync response"))?;
        let total = raw.ciphers.len();
        let ciphers: Vec<CipherRaw> = raw
            .ciphers
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        Ok(SyncResponse {
            skipped_ciphers: total - ciphers.len(),
            profile: raw.profile,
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
            return Err(map_error(status, &text));
        }
        SyncResponse::from_json(&text)
    }
}

#[cfg(test)]
mod tests {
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
}
