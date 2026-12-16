//! Item summaries (non-secret, for the list and the search index) and on-demand reveal of
//! one field.
//!
//! `reprompt` values come from bitwarden/server at commit
//! 1115778cd68190375a909d700483ba70c0d7e9bd, `src/Core/Vault/Enums/CipherRepromptType.cs`
//! (None = 0, Password = 1). Any non-zero value counts as reprompt (fail closed).
//!
//! A summary never holds a secret. A secret leaves this module only as `Zeroizing<String>`
//! from `reveal`.

use std::fmt;

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::api::sync::CipherRaw;
use crate::crypto::{EncString, SymmetricKey};
use crate::session::KeyChain;
use crate::vault::model::{
    parse_fields, parse_kind, CardEnc, CipherKind, FieldKind, IdentityFieldName, UriMatchType,
};
use crate::{Error, Result};

/// One item of one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ItemId {
    pub account: Uuid,
    pub cipher: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryKind {
    Login,
    SecureNote,
    Card,
    Identity,
    SshKey,
    /// A cipher type the core does not model (server types 6 to 8 and future types).
    /// It stays searchable by name; only `Notes` and `Custom` fields can be revealed.
    Other,
}

/// The non-secret, decrypted view of an item.
#[derive(Clone)]
pub struct ItemSummary {
    pub id: ItemId,
    pub org_id: Option<Uuid>,
    pub kind: SummaryKind,
    pub name: String,
    /// Login: username. Card: `"<brand> •••• <last 4>"`. Identity: first and last name.
    /// SSH key: fingerprint. Others: `None`.
    pub subtitle: Option<String>,
    /// The URIs that decrypted. A URI that is absent or does not decrypt is left out; the
    /// others keep their index in the item (for `FieldRef::Uri`).
    pub uris: Vec<SummaryUri>,
    pub favorite: bool,
    pub reprompt: bool,
    pub view_password: bool,
    pub has_totp: bool,
    pub has_password: bool,
    /// `(index for FieldRef::Custom, name, kind)`.
    pub field_names: Vec<(usize, String, FieldKind)>,
    /// The item has notes. The notes themselves are not in the summary.
    pub has_notes: bool,
    /// Card: the card fields that have a value (`CardNumber`, `CardExpiry`, `CardCode`, in
    /// this order). Empty for other kinds. Names only, never values.
    pub card_fields: Vec<FieldRef>,
    /// Identity: the identity fields that have a value, in the order of
    /// `IdentityFieldName`. Empty for other kinds. Names only, never values.
    pub identity_fields: Vec<IdentityFieldName>,
    /// SSH key: the item has a private key.
    pub has_ssh_private_key: bool,
}

/// One login URI of a summary.
#[derive(Clone, PartialEq, Eq)]
pub struct SummaryUri {
    /// The index in the item's URI list: `FieldRef::Uri(index)` reveals this URI.
    pub index: usize,
    pub uri: String,
    /// The per-URI match type (`None` = the account default).
    pub match_type: Option<UriMatchType>,
}

/// Debug shows the index and match type only, not the URI.
impl fmt::Debug for SummaryUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SummaryUri")
            .field("index", &self.index)
            .field("match_type", &self.match_type)
            .finish_non_exhaustive()
    }
}

/// Wipes the decrypted text (name, subtitle, URIs, custom field names).
impl zeroize::Zeroize for ItemSummary {
    fn zeroize(&mut self) {
        self.name.zeroize();
        self.subtitle.zeroize();
        for u in &mut self.uris {
            u.uri.zeroize();
        }
        self.uris.clear();
        for (_, name, _) in &mut self.field_names {
            name.zeroize();
        }
    }
}

/// Debug shows the flags and counts only, not the user's text.
impl fmt::Debug for ItemSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ItemSummary")
            .field("id", &self.id)
            .field("org_id", &self.org_id)
            .field("kind", &self.kind)
            .field("has_subtitle", &self.subtitle.is_some())
            .field("uris", &self.uris.len())
            .field("favorite", &self.favorite)
            .field("reprompt", &self.reprompt)
            .field("view_password", &self.view_password)
            .field("has_totp", &self.has_totp)
            .field("has_password", &self.has_password)
            .field("fields", &self.field_names.len())
            .field("has_notes", &self.has_notes)
            .field("card_fields", &self.card_fields)
            .field("identity_fields", &self.identity_fields)
            .field("has_ssh_private_key", &self.has_ssh_private_key)
            .finish_non_exhaustive()
    }
}

/// One revealable field of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldRef {
    Username,
    Password,
    /// The TOTP seed (the code is made elsewhere).
    Totp,
    Notes,
    CardNumber,
    CardCode,
    CardExpiry,
    IdentityField(IdentityFieldName),
    SshPrivateKey,
    SshPublicKey,
    Custom(usize),
    Uri(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevealPurpose {
    Display,
    Copy,
    Fill,
}

/// How long a `RepromptGrant` stays valid after it is issued.
pub const REPROMPT_GRANT_TTL_SECS: u64 = 5 * 60;

/// Proof that the user typed the master password again for a reprompt item.
/// Only the crate makes one. It is bound to one account and expires
/// `REPROMPT_GRANT_TTL_SECS` after it is issued.
pub struct RepromptGrant {
    account: Uuid,
    expires_at: u64,
}

impl RepromptGrant {
    pub(crate) fn issue(account: Uuid, now_unix: u64) -> RepromptGrant {
        RepromptGrant {
            account,
            expires_at: now_unix.saturating_add(REPROMPT_GRANT_TTL_SECS),
        }
    }

    /// True for a grant of `account` that has not expired at `now_unix`.
    pub(crate) fn is_valid_for(&self, account: Uuid, now_unix: u64) -> bool {
        self.account == account && now_unix < self.expires_at
    }

    #[cfg(test)]
    pub(crate) fn new_for_tests() -> RepromptGrant {
        RepromptGrant {
            account: Uuid::nil(),
            expires_at: u64::MAX,
        }
    }
}

impl fmt::Debug for RepromptGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RepromptGrant")
    }
}

/// How a field is guarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldSensitivity {
    /// Never guarded.
    Plain,
    /// Needs a grant when the item has reprompt.
    Secret,
    /// Like `Secret`, and with `view_password == false` it can only be filled.
    Password,
}

/// Classifies a field. `custom_kind` is the kind of the custom field for `Custom`; a
/// `Custom` with an unknown kind is treated as `Password` (fail closed).
pub fn sensitivity(field: FieldRef, custom_kind: Option<FieldKind>) -> FieldSensitivity {
    use FieldSensitivity::*;
    use IdentityFieldName as N;
    match field {
        // The TOTP seed follows "hide password" like the password (it lets anyone make
        // codes forever). `Account::totp` still makes the code through the fill path.
        FieldRef::Password | FieldRef::Totp => Password,
        FieldRef::Notes
        | FieldRef::CardNumber
        | FieldRef::CardCode
        | FieldRef::SshPrivateKey
        | FieldRef::IdentityField(N::Ssn | N::PassportNumber | N::LicenseNumber) => Secret,
        FieldRef::Custom(_) => match custom_kind {
            Some(FieldKind::Text | FieldKind::Boolean | FieldKind::Linked) => Plain,
            Some(FieldKind::Hidden) | None => Password,
        },
        FieldRef::Username
        | FieldRef::CardExpiry
        | FieldRef::IdentityField(_)
        | FieldRef::SshPublicKey
        | FieldRef::Uri(_) => Plain,
    }
}

/// Decrypts to a plain `String`. Only for values that are not secret.
fn plain(e: &Option<EncString>, key: &SymmetricKey) -> Option<String> {
    let z = e.as_ref()?.decrypt_to_string(key).ok()?;
    Some(z.as_str().to_owned())
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.trim().is_empty())
}

/// Builds the summary. A name that does not decrypt fails the item; any other field that
/// does not decrypt is left empty.
pub fn summarize(raw: &CipherRaw, keys: &KeyChain, account: Uuid) -> Result<ItemSummary> {
    let key = keys.key_for(raw)?;
    let name = raw.name.decrypt_to_string(&key)?.as_str().to_owned();
    // A type the core does not model stays searchable as `Other`.
    let kind = parse_kind(raw).ok();

    let mut uris = Vec::new();
    let mut has_totp = false;
    let mut has_password = false;
    let mut card_fields = Vec::new();
    let mut identity_fields = Vec::new();
    let mut has_ssh_private_key = false;
    let (summary_kind, subtitle) = match &kind {
        Some(CipherKind::Login(l)) => {
            has_totp = l.totp.is_some();
            has_password = l.password.is_some();
            for (index, u) in l.uris.iter().enumerate() {
                if let Some(uri) = plain(&u.uri, &key) {
                    uris.push(SummaryUri {
                        index,
                        uri,
                        match_type: u.match_type,
                    });
                }
            }
            (SummaryKind::Login, non_empty(plain(&l.username, &key)))
        }
        Some(CipherKind::SecureNote) => (SummaryKind::SecureNote, None),
        Some(CipherKind::Card(c)) => {
            card_fields = present_card_fields(c);
            (SummaryKind::Card, card_subtitle(c, &key))
        }
        Some(CipherKind::Identity(i)) => {
            identity_fields = IDENTITY_FIELDS
                .into_iter()
                .filter(|n| i.get(*n).is_some())
                .collect();
            let parts: Vec<String> = [&i.first_name, &i.last_name]
                .into_iter()
                .filter_map(|p| non_empty(plain(p, &key)))
                .collect();
            (SummaryKind::Identity, non_empty(Some(parts.join(" "))))
        }
        Some(CipherKind::SshKey(s)) => {
            has_ssh_private_key = s.private_key.is_some();
            (SummaryKind::SshKey, non_empty(plain(&s.fingerprint, &key)))
        }
        None => (SummaryKind::Other, None),
    };

    let field_names = parse_fields(raw)
        .into_iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let name = match &f.name {
                None => String::new(),
                Some(_) => plain(&f.name, &key)?,
            };
            Some((i, name, f.kind))
        })
        .collect();

    Ok(ItemSummary {
        id: ItemId {
            account,
            cipher: raw.id,
        },
        org_id: raw.organization_id,
        kind: summary_kind,
        name,
        subtitle,
        uris,
        favorite: raw.favorite,
        reprompt: raw.reprompt != 0,
        view_password: raw.view_password,
        has_totp,
        has_password,
        field_names,
        has_notes: raw.notes.is_some(),
        card_fields,
        identity_fields,
        has_ssh_private_key,
    })
}

/// Every identity field, in the order the summary lists them.
const IDENTITY_FIELDS: [IdentityFieldName; 18] = {
    use IdentityFieldName as N;
    [
        N::Title,
        N::FirstName,
        N::MiddleName,
        N::LastName,
        N::Address1,
        N::Address2,
        N::Address3,
        N::City,
        N::State,
        N::PostalCode,
        N::Country,
        N::Company,
        N::Email,
        N::Phone,
        N::Ssn,
        N::Username,
        N::PassportNumber,
        N::LicenseNumber,
    ]
};

/// The card fields that `reveal` can give for this card (same presence rules).
fn present_card_fields(c: &CardEnc) -> Vec<FieldRef> {
    let mut out = Vec::new();
    if c.number.is_some() {
        out.push(FieldRef::CardNumber);
    }
    if c.exp_month.is_some() || c.exp_year.is_some() {
        out.push(FieldRef::CardExpiry);
    }
    if c.code.is_some() {
        out.push(FieldRef::CardCode);
    }
    out
}

/// `"<brand> •••• <last 4>"`. The full number lives only in a `Zeroizing` buffer inside this
/// function. A number with four digits or less shows no digits.
fn card_subtitle(c: &CardEnc, key: &SymmetricKey) -> Option<String> {
    let brand = non_empty(plain(&c.brand, key)).map(|b| b.trim().to_owned());
    let last4 = c.number.as_ref().and_then(|n| {
        let full = n.decrypt_to_string(key).ok()?;
        if full.chars().filter(char::is_ascii_digit).count() <= 4 {
            return None;
        }
        let mut last: Vec<char> = full
            .chars()
            .rev()
            .filter(char::is_ascii_digit)
            .take(4)
            .collect();
        drop(full);
        last.reverse();
        Some(last.into_iter().collect::<String>())
    });
    match (brand, last4) {
        (Some(b), Some(l)) => Some(format!("{b} •••• {l}")),
        (None, Some(l)) => Some(format!("•••• {l}")),
        (Some(b), None) => Some(b),
        (None, None) => None,
    }
}

/// Where a revealed value comes from.
enum Source<'a> {
    One(&'a EncString),
    Expiry(Option<&'a EncString>, Option<&'a EncString>),
}

const NOT_PRESENT: Error = Error::Protocol("field not present");

/// Decrypts one field. See `FieldSensitivity` for the reprompt and hide-password rules.
/// A field the item does not have is `Protocol("field not present")`.
///
/// This takes any grant as proof: the caller (`Account::reveal`) first drops a grant of
/// another account or an expired one. So it is crate-private.
pub(crate) fn reveal(
    raw: &CipherRaw,
    keys: &KeyChain,
    field: FieldRef,
    purpose: RevealPurpose,
    grant: Option<&RepromptGrant>,
) -> Result<Zeroizing<String>> {
    let kind = parse_kind(raw).ok();
    let fields = parse_fields(raw);
    let mut custom_kind = None;
    let source = match (field, &kind) {
        (FieldRef::Notes, _) => raw.notes.as_ref().map(Source::One),
        (FieldRef::Custom(i), _) => fields.get(i).and_then(|f| {
            custom_kind = Some(f.kind);
            f.value.as_ref().map(Source::One)
        }),
        (FieldRef::Username, Some(CipherKind::Login(l))) => l.username.as_ref().map(Source::One),
        (FieldRef::Password, Some(CipherKind::Login(l))) => l.password.as_ref().map(Source::One),
        (FieldRef::Totp, Some(CipherKind::Login(l))) => l.totp.as_ref().map(Source::One),
        (FieldRef::Uri(i), Some(CipherKind::Login(l))) => {
            l.uris.get(i).and_then(|u| u.uri.as_ref()).map(Source::One)
        }
        (FieldRef::CardNumber, Some(CipherKind::Card(c))) => c.number.as_ref().map(Source::One),
        (FieldRef::CardCode, Some(CipherKind::Card(c))) => c.code.as_ref().map(Source::One),
        (FieldRef::CardExpiry, Some(CipherKind::Card(c))) => {
            match (c.exp_month.as_ref(), c.exp_year.as_ref()) {
                (None, None) => None,
                (m, y) => Some(Source::Expiry(m, y)),
            }
        }
        (FieldRef::IdentityField(n), Some(CipherKind::Identity(i))) => i.get(n).map(Source::One),
        (FieldRef::SshPrivateKey, Some(CipherKind::SshKey(s))) => {
            s.private_key.as_ref().map(Source::One)
        }
        (FieldRef::SshPublicKey, Some(CipherKind::SshKey(s))) => {
            s.public_key.as_ref().map(Source::One)
        }
        _ => None,
    }
    .ok_or(NOT_PRESENT)?;

    let level = sensitivity(field, custom_kind);
    if level != FieldSensitivity::Plain && raw.reprompt != 0 && grant.is_none() {
        return Err(Error::RepromptRequired);
    }
    if level == FieldSensitivity::Password && !raw.view_password && purpose != RevealPurpose::Fill {
        return Err(Error::PasswordHidden);
    }

    let key = keys.key_for(raw)?;
    match source {
        Source::One(e) => e.decrypt_to_string(&key),
        Source::Expiry(m, y) => {
            let m = m.map(|m| m.decrypt_to_string(&key)).transpose()?;
            let y = y.map(|y| y.decrypt_to_string(&key)).transpose()?;
            let mut out = Zeroizing::new(String::with_capacity(16));
            if let Some(m) = &m {
                let m = m.trim();
                if m.len() == 1 {
                    out.push('0');
                }
                out.push_str(m);
            }
            if let Some(y) = &y {
                if !out.is_empty() {
                    out.push('/');
                }
                out.push_str(y.trim());
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const ACC: Uuid = Uuid::from_u128(0xacc);
    const ORG: Uuid = Uuid::from_u128(0x0f6);
    const CIPHER: &str = "99999999-0000-0000-0000-000000000009";

    const PASSWORD: &str = "S3cret-Pass!";
    const TOTP: &str = "JBSWY3DPEHPK3PXP";
    const NOTE: &str = "NOTE-TEXT-very-private";
    const HIDDEN: &str = "HIDDEN-CUSTOM-VALUE";
    const CARD_NUMBER: &str = "4111 1111 1111 1234";
    const CARD_CODE: &str = "737";
    const SSH_PRIVATE: &str = "-----BEGIN OPENSSH PRIVATE KEY-----xyz";
    const SSN: &str = "123-45-6789";

    fn e(k: &SymmetricKey, s: &str) -> String {
        EncString::encrypt(s.as_bytes(), k).to_string()
    }

    fn cipher(k: &SymmetricKey, ty: u8, extra: Value) -> CipherRaw {
        let mut v = json!({ "id": CIPHER, "type": ty, "name": e(k, "My Item") });
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    fn login(k: &SymmetricKey, extra: Value) -> CipherRaw {
        let mut base = json!({
            "notes": e(k, NOTE),
            "login": {
                "username": e(k, "alice"),
                "password": e(k, PASSWORD),
                "totp": e(k, TOTP),
                "uris": [{ "uri": e(k, "https://a.example"), "match": 0 },
                         { "uri": e(k, "https://b.example") }],
            },
            "fields": [
                { "type": 0, "name": e(k, "pin label"), "value": e(k, "visible") },
                { "type": 1, "name": e(k, "api key"), "value": e(k, HIDDEN) },
                { "type": 2, "name": e(k, "flag"), "value": e(k, "true") },
            ],
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        cipher(k, 1, base)
    }

    fn card(k: &SymmetricKey, brand: Option<&str>, number: Option<&str>) -> CipherRaw {
        cipher(
            k,
            3,
            json!({ "card": {
                "cardholderName": e(k, "Alice A"),
                "brand": brand.map(|b| e(k, b)),
                "number": number.map(|n| e(k, n)),
                "expMonth": e(k, "3"),
                "expYear": e(k, "2031"),
                "code": e(k, CARD_CODE),
            }}),
        )
    }

    fn chain(user: &SymmetricKey) -> KeyChain {
        KeyChain::for_tests(user.clone(), Vec::new())
    }

    fn rev(
        c: &CipherRaw,
        keys: &KeyChain,
        f: FieldRef,
        p: RevealPurpose,
        g: Option<&RepromptGrant>,
    ) -> Result<String> {
        reveal(c, keys, f, p, g).map(|z| z.to_string())
    }

    fn all_text(s: &ItemSummary) -> String {
        let mut t = format!("{s:?}|{}|{:?}", s.name, s.subtitle);
        for u in &s.uris {
            t.push('|');
            t.push_str(&u.uri);
        }
        for (_, n, _) in &s.field_names {
            t.push('|');
            t.push_str(n);
        }
        t
    }

    #[test]
    fn summary_has_no_secret_fields() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let ssh = cipher(
            &k,
            5,
            json!({ "notes": e(&k, NOTE), "sshKey": {
                "privateKey": e(&k, SSH_PRIVATE), "publicKey": e(&k, "ssh-ed25519 AAA"),
                "keyFingerprint": e(&k, "SHA256:fp") }}),
        );
        let ident = cipher(
            &k,
            4,
            json!({ "identity": { "firstName": e(&k, "Al"), "ssn": e(&k, SSN) }}),
        );
        let secrets = [
            PASSWORD,
            TOTP,
            NOTE,
            HIDDEN,
            CARD_NUMBER,
            "41111111",
            "4111 1111",
            CARD_CODE,
            SSH_PRIVATE,
            SSN,
        ];
        for c in [
            login(&k, json!({})),
            card(&k, Some("Visa"), Some(CARD_NUMBER)),
            ssh,
            ident,
        ] {
            let s = summarize(&c, &keys, ACC).unwrap();
            let text = all_text(&s);
            for secret in secrets {
                assert!(!text.contains(secret), "{secret} leaked into the summary");
            }
        }
    }

    #[test]
    fn summary_debug_hides_user_text() {
        let k = SymmetricKey::generate();
        let s = summarize(&login(&k, json!({})), &chain(&k), ACC).unwrap();
        let d = format!("{s:?}");
        for t in ["My Item", "alice", "a.example", "api key"] {
            assert!(!d.contains(t), "{t} in Debug");
        }
    }

    #[test]
    fn login_summary_has_flags_uris_and_field_names() {
        let k = SymmetricKey::generate();
        let c = login(&k, json!({ "favorite": true }));
        let s = summarize(&c, &chain(&k), ACC).unwrap();
        assert_eq!(
            s.id,
            ItemId {
                account: ACC,
                cipher: CIPHER.parse().unwrap()
            }
        );
        assert_eq!(s.kind, SummaryKind::Login);
        assert_eq!(s.name, "My Item");
        assert_eq!(s.subtitle.as_deref(), Some("alice"));
        let uris: Vec<_> = s
            .uris
            .iter()
            .map(|u| (u.index, u.uri.as_str(), u.match_type))
            .collect();
        assert_eq!(
            uris,
            vec![
                (0, "https://a.example", Some(UriMatchType::Domain)),
                (1, "https://b.example", None)
            ]
        );
        assert!(s.favorite && !s.reprompt && s.view_password && s.has_totp && s.has_password);
        assert_eq!(
            s.field_names,
            vec![
                (0, "pin label".to_string(), FieldKind::Text),
                (1, "api key".to_string(), FieldKind::Hidden),
                (2, "flag".to_string(), FieldKind::Boolean),
            ]
        );
        let bare = cipher(&k, 1, json!({ "reprompt": 1, "viewPassword": false }));
        let s = summarize(&bare, &chain(&k), ACC).unwrap();
        assert!(!s.has_totp && !s.has_password && s.reprompt && !s.view_password);
        assert_eq!(s.subtitle, None);
    }

    #[test]
    fn other_kinds_have_their_subtitles() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let note = cipher(
            &k,
            2,
            json!({ "notes": e(&k, NOTE), "secureNote": {"type": 0} }),
        );
        let s = summarize(&note, &keys, ACC).unwrap();
        assert_eq!((s.kind, s.subtitle), (SummaryKind::SecureNote, None));
        let id = cipher(
            &k,
            4,
            json!({ "identity": { "firstName": e(&k, "Ada"), "middleName": e(&k, "X"),
                    "lastName": e(&k, "Lovelace") }}),
        );
        let s = summarize(&id, &keys, ACC).unwrap();
        assert_eq!(s.kind, SummaryKind::Identity);
        assert_eq!(s.subtitle.as_deref(), Some("Ada Lovelace"));
        let ssh = cipher(
            &k,
            5,
            json!({ "sshKey": { "keyFingerprint": e(&k, "SHA256:fp") }}),
        );
        let s = summarize(&ssh, &keys, ACC).unwrap();
        assert_eq!(s.kind, SummaryKind::SshKey);
        assert_eq!(s.subtitle.as_deref(), Some("SHA256:fp"));
    }

    #[test]
    fn summary_lists_present_fields_only() {
        use IdentityFieldName as N;
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        // Login with notes: notes are listed, card / identity / ssh lists stay empty.
        let s = summarize(&login(&k, json!({})), &keys, ACC).unwrap();
        assert!(s.has_notes);
        assert!(s.card_fields.is_empty() && s.identity_fields.is_empty());
        assert!(!s.has_ssh_private_key);
        // No notes.
        let s = summarize(&login(&k, json!({ "notes": null })), &keys, ACC).unwrap();
        assert!(!s.has_notes);

        // A card with number, expiry and code; one without code and expiry.
        let s = summarize(&card(&k, Some("Visa"), Some(CARD_NUMBER)), &keys, ACC).unwrap();
        assert_eq!(
            s.card_fields,
            [
                FieldRef::CardNumber,
                FieldRef::CardExpiry,
                FieldRef::CardCode
            ]
        );
        let c = cipher(&k, 3, json!({ "card": { "number": e(&k, CARD_NUMBER) } }));
        let s = summarize(&c, &keys, ACC).unwrap();
        assert_eq!(s.card_fields, [FieldRef::CardNumber]);
        // Only the year counts as an expiry too.
        let c = cipher(&k, 3, json!({ "card": { "expYear": e(&k, "2031") } }));
        let s = summarize(&c, &keys, ACC).unwrap();
        assert_eq!(s.card_fields, [FieldRef::CardExpiry]);

        // Identity: the fields with a value, in the order of `IdentityFieldName`.
        let c = cipher(
            &k,
            4,
            json!({ "identity": { "email": e(&k, "a@b.c"), "firstName": e(&k, "Al"),
                    "ssn": e(&k, SSN), "phone": null } }),
        );
        let s = summarize(&c, &keys, ACC).unwrap();
        assert_eq!(s.identity_fields, [N::FirstName, N::Email, N::Ssn]);
        assert!(s.card_fields.is_empty());

        // SSH key with and without the private key.
        let c = cipher(
            &k,
            5,
            json!({ "sshKey": { "privateKey": e(&k, SSH_PRIVATE), "keyFingerprint": e(&k, "fp") } }),
        );
        assert!(summarize(&c, &keys, ACC).unwrap().has_ssh_private_key);
        let c = cipher(
            &k,
            5,
            json!({ "sshKey": { "keyFingerprint": e(&k, "fp") } }),
        );
        assert!(!summarize(&c, &keys, ACC).unwrap().has_ssh_private_key);

        // The lists name fields only: no value leaks into the summary or its Debug.
        let c = cipher(&k, 4, json!({ "identity": { "ssn": e(&k, SSN) } }));
        let s = summarize(&c, &keys, ACC).unwrap();
        assert!(!all_text(&s).contains(SSN));
    }

    #[test]
    fn card_summary_shows_brand_and_last_four() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let sub = |b: Option<&str>, n: Option<&str>| {
            summarize(&card(&k, b, n), &keys, ACC).unwrap().subtitle
        };
        let s = summarize(&card(&k, Some("Visa"), Some(CARD_NUMBER)), &keys, ACC).unwrap();
        assert_eq!(s.kind, SummaryKind::Card);
        assert_eq!(s.subtitle.as_deref(), Some("Visa •••• 1234"));
        assert_eq!(
            sub(None, Some("5500000000000004")).as_deref(),
            Some("•••• 0004")
        );
        assert_eq!(sub(Some("Amex"), None).as_deref(), Some("Amex"));
        assert_eq!(sub(None, None), None);
        // A number of four digits or less is never shown: last four would be all of it.
        assert_eq!(sub(Some("Visa"), Some("1234")).as_deref(), Some("Visa"));
    }

    #[test]
    fn bad_username_keeps_item_with_empty_subtitle() {
        let k = SymmetricKey::generate();
        let other = SymmetricKey::generate();
        let c = cipher(
            &k,
            1,
            json!({ "login": { "username": e(&other, "alice"), "password": e(&k, PASSWORD),
                    "uris": [{ "uri": e(&other, "https://bad") }, { "uri": e(&k, "https://ok") }] },
                    "fields": [{ "type": 0, "name": e(&other, "bad"), "value": e(&k, "v") },
                               { "type": 0, "value": e(&k, "v") }] }),
        );
        let s = summarize(&c, &chain(&k), ACC).unwrap();
        assert_eq!(s.name, "My Item");
        assert_eq!(s.subtitle, None);
        let uris: Vec<_> = s.uris.iter().map(|u| (u.index, u.uri.as_str())).collect();
        assert_eq!(uris, vec![(1, "https://ok")]);
        // A name that does not decrypt is left out; an absent name is empty. Indexes stay.
        assert_eq!(s.field_names, vec![(1, String::new(), FieldKind::Text)]);
        assert!(s.has_password);
    }

    #[test]
    fn summary_uri_index_reveals_the_same_uri() {
        let k = SymmetricKey::generate();
        let other = SymmetricKey::generate();
        let c = cipher(
            &k,
            1,
            json!({ "login": { "uris": [
                { "uri": e(&other, "https://bad") },
                { "match": 3 },
                { "uri": e(&k, "https://ok"), "match": 1 },
            ] } }),
        );
        let keys = chain(&k);
        let s = summarize(&c, &keys, ACC).unwrap();
        assert_eq!(s.uris.len(), 1);
        assert_eq!(s.uris[0].index, 2);
        assert_eq!(s.uris[0].match_type, Some(UriMatchType::Host));
        for u in &s.uris {
            let got = rev(&c, &keys, FieldRef::Uri(u.index), RevealPurpose::Copy, None);
            assert_eq!(got.ok().as_deref(), Some(u.uri.as_str()));
        }
    }

    #[test]
    fn bad_name_fails_the_item() {
        let k = SymmetricKey::generate();
        let c = cipher(&SymmetricKey::generate(), 1, json!({}));
        assert!(summarize(&c, &chain(&k), ACC).is_err());
    }

    #[test]
    fn reveal_password_for_copy() {
        let k = SymmetricKey::generate();
        let c = login(&k, json!({}));
        let keys = chain(&k);
        let r = reveal(&c, &keys, FieldRef::Password, RevealPurpose::Copy, None).unwrap();
        assert_eq!(r.as_str(), PASSWORD);
        let get = |f| rev(&c, &keys, f, RevealPurpose::Display, None).unwrap();
        assert_eq!(get(FieldRef::Username), "alice");
        assert_eq!(get(FieldRef::Totp), TOTP);
        assert_eq!(get(FieldRef::Notes), NOTE);
        assert_eq!(get(FieldRef::Uri(1)), "https://b.example");
        assert_eq!(get(FieldRef::Custom(0)), "visible");
        assert_eq!(get(FieldRef::Custom(1)), HIDDEN);
    }

    #[test]
    fn reveal_card_identity_and_ssh_fields() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let get = |c: &CipherRaw, f| rev(c, &keys, f, RevealPurpose::Display, None).unwrap();
        let c = card(&k, Some("Visa"), Some(CARD_NUMBER));
        assert_eq!(get(&c, FieldRef::CardNumber), CARD_NUMBER);
        assert_eq!(get(&c, FieldRef::CardCode), CARD_CODE);
        assert_eq!(get(&c, FieldRef::CardExpiry), "03/2031");
        let i = cipher(
            &k,
            4,
            json!({ "identity": { "email": e(&k, "a@b.c"), "ssn": e(&k, SSN) }}),
        );
        assert_eq!(
            get(&i, FieldRef::IdentityField(IdentityFieldName::Email)),
            "a@b.c"
        );
        assert_eq!(
            get(&i, FieldRef::IdentityField(IdentityFieldName::Ssn)),
            SSN
        );
        let s = cipher(
            &k,
            5,
            json!({ "sshKey": { "privateKey": e(&k, SSH_PRIVATE), "publicKey": e(&k, "ssh-ed25519 AAA") }}),
        );
        assert_eq!(get(&s, FieldRef::SshPrivateKey), SSH_PRIVATE);
        assert_eq!(get(&s, FieldRef::SshPublicKey), "ssh-ed25519 AAA");
    }

    #[test]
    fn missing_field_is_protocol_error() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let bare = cipher(&k, 1, json!({ "login": {} }));
        for f in [
            FieldRef::Totp,
            FieldRef::Password,
            FieldRef::Notes,
            FieldRef::Custom(0),
            FieldRef::Uri(0),
            FieldRef::CardNumber,
            FieldRef::SshPrivateKey,
            FieldRef::IdentityField(IdentityFieldName::Ssn),
        ] {
            let e = reveal(&bare, &keys, f, RevealPurpose::Fill, None).unwrap_err();
            assert!(
                matches!(e, Error::Protocol("field not present")),
                "{f:?}: {e:?}"
            );
        }
    }

    #[test]
    fn reprompt_item_needs_grant() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let grant = RepromptGrant::new_for_tests();
        // 2 is not a known value: it still counts as reprompt.
        for level in [1, 2] {
            let c = login(&k, json!({ "reprompt": level }));
            for f in [
                FieldRef::Password,
                FieldRef::Totp,
                FieldRef::Notes,
                FieldRef::Custom(1),
            ] {
                for p in [
                    RevealPurpose::Display,
                    RevealPurpose::Copy,
                    RevealPurpose::Fill,
                ] {
                    let e = reveal(&c, &keys, f, p, None).unwrap_err();
                    assert!(matches!(e, Error::RepromptRequired), "{f:?} {p:?}");
                    assert!(reveal(&c, &keys, f, p, Some(&grant)).is_ok());
                }
            }
        }
        let c = card(&k, Some("Visa"), Some(CARD_NUMBER));
        let mut c2 = c.clone();
        c2.reprompt = 1;
        for f in [FieldRef::CardNumber, FieldRef::CardCode] {
            assert!(reveal(&c, &keys, f, RevealPurpose::Copy, None).is_ok());
            assert!(matches!(
                reveal(&c2, &keys, f, RevealPurpose::Copy, None),
                Err(Error::RepromptRequired)
            ));
        }
    }

    #[test]
    fn every_secret_field_of_a_reprompt_item_needs_a_grant() {
        use IdentityFieldName as N;
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let grant = RepromptGrant::new_for_tests();
        let mut card = card(&k, Some("Visa"), Some(CARD_NUMBER));
        card.reprompt = 1;
        let cases: Vec<(CipherRaw, Vec<FieldRef>)> = vec![
            (
                login(&k, json!({ "reprompt": 1 })),
                vec![
                    FieldRef::Password,
                    FieldRef::Totp,
                    FieldRef::Notes,
                    FieldRef::Custom(1), // Hidden custom field
                ],
            ),
            (card, vec![FieldRef::CardNumber, FieldRef::CardCode]),
            (
                cipher(
                    &k,
                    5,
                    json!({ "reprompt": 1, "sshKey": { "privateKey": e(&k, SSH_PRIVATE),
                        "publicKey": e(&k, "ssh-ed25519 AAA") } }),
                ),
                vec![FieldRef::SshPrivateKey],
            ),
            (
                cipher(
                    &k,
                    4,
                    json!({ "reprompt": 1, "identity": { "ssn": e(&k, SSN),
                        "passportNumber": e(&k, "P123"), "licenseNumber": e(&k, "L456") } }),
                ),
                vec![
                    FieldRef::IdentityField(N::Ssn),
                    FieldRef::IdentityField(N::PassportNumber),
                    FieldRef::IdentityField(N::LicenseNumber),
                ],
            ),
        ];
        let mut checked = 0;
        for (c, fields) in &cases {
            for &f in fields {
                assert_ne!(
                    sensitivity(f, Some(FieldKind::Hidden)),
                    FieldSensitivity::Plain
                );
                for p in [
                    RevealPurpose::Display,
                    RevealPurpose::Copy,
                    RevealPurpose::Fill,
                ] {
                    let e = reveal(c, &keys, f, p, None).unwrap_err();
                    assert!(matches!(e, Error::RepromptRequired), "{f:?} {p:?}: {e:?}");
                    assert!(reveal(c, &keys, f, p, Some(&grant)).is_ok(), "{f:?} {p:?}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 10 * 3);
    }

    #[test]
    fn reprompt_non_secret_field_needs_no_grant() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let c = login(&k, json!({ "reprompt": 1 }));
        for f in [FieldRef::Username, FieldRef::Uri(0), FieldRef::Custom(0)] {
            assert!(
                rev(&c, &keys, f, RevealPurpose::Copy, None).is_ok(),
                "{f:?}"
            );
        }
        assert_eq!(
            rev(&c, &keys, FieldRef::Username, RevealPurpose::Display, None).unwrap(),
            "alice"
        );
        let mut card = card(&k, None, Some(CARD_NUMBER));
        card.reprompt = 1;
        assert!(rev(
            &card,
            &keys,
            FieldRef::CardExpiry,
            RevealPurpose::Copy,
            None
        )
        .is_ok());
    }

    #[test]
    fn hidden_password_cannot_display_or_copy_but_can_fill() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let c = login(&k, json!({ "viewPassword": false }));
        for p in [RevealPurpose::Display, RevealPurpose::Copy] {
            let e = reveal(&c, &keys, FieldRef::Password, p, None).unwrap_err();
            assert!(matches!(e, Error::PasswordHidden), "{p:?}");
        }
        assert_eq!(
            rev(&c, &keys, FieldRef::Password, RevealPurpose::Fill, None).unwrap(),
            PASSWORD
        );
        // Username is not covered by "hide password".
        assert!(rev(&c, &keys, FieldRef::Username, RevealPurpose::Copy, None).is_ok());
        // The TOTP seed follows "hide password" like the password: fill only.
        for p in [RevealPurpose::Display, RevealPurpose::Copy] {
            assert!(matches!(
                reveal(&c, &keys, FieldRef::Totp, p, None),
                Err(Error::PasswordHidden)
            ));
        }
        assert_eq!(
            rev(&c, &keys, FieldRef::Totp, RevealPurpose::Fill, None).unwrap(),
            TOTP
        );
        // Reprompt is checked as well: a hidden reprompt password needs a grant to fill.
        let c = login(&k, json!({ "viewPassword": false, "reprompt": 1 }));
        assert!(matches!(
            reveal(&c, &keys, FieldRef::Password, RevealPurpose::Fill, None),
            Err(Error::RepromptRequired)
        ));
        let g = RepromptGrant::new_for_tests();
        assert!(matches!(
            reveal(&c, &keys, FieldRef::Password, RevealPurpose::Copy, Some(&g)),
            Err(Error::PasswordHidden)
        ));
        assert!(reveal(&c, &keys, FieldRef::Password, RevealPurpose::Fill, Some(&g)).is_ok());
    }

    #[test]
    fn hidden_custom_field_follows_view_password() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        let c = login(&k, json!({ "viewPassword": false }));
        for p in [RevealPurpose::Display, RevealPurpose::Copy] {
            assert!(matches!(
                reveal(&c, &keys, FieldRef::Custom(1), p, None),
                Err(Error::PasswordHidden)
            ));
            assert_eq!(
                rev(&c, &keys, FieldRef::Custom(0), p, None).unwrap(),
                "visible"
            );
            assert_eq!(
                rev(&c, &keys, FieldRef::Custom(2), p, None).unwrap(),
                "true"
            );
        }
        assert_eq!(
            rev(&c, &keys, FieldRef::Custom(1), RevealPurpose::Fill, None).unwrap(),
            HIDDEN
        );
    }

    #[test]
    fn org_item_uses_org_key() {
        let user = SymmetricKey::generate();
        let org = SymmetricKey::generate();
        let keys = KeyChain::for_tests(user, vec![(ORG, org.clone())]);
        let c = login(&org, json!({ "organizationId": ORG.to_string() }));
        let s = summarize(&c, &keys, ACC).unwrap();
        assert_eq!(s.org_id, Some(ORG));
        assert_eq!(s.name, "My Item");
        assert_eq!(s.subtitle.as_deref(), Some("alice"));
        assert_eq!(
            rev(&c, &keys, FieldRef::Password, RevealPurpose::Copy, None).unwrap(),
            PASSWORD
        );
        // Org missing from the key chain: the item fails on its own.
        let lone = KeyChain::for_tests(SymmetricKey::generate(), Vec::new());
        assert!(summarize(&c, &lone, ACC).is_err());
    }

    #[test]
    fn item_key_is_used() {
        let user = SymmetricKey::generate();
        let item = SymmetricKey::generate();
        let mut c = login(&item, json!({}));
        c.key = Some(EncString::encrypt(&item.to_bytes(), &user));
        let keys = chain(&user);
        let s = summarize(&c, &keys, ACC).unwrap();
        assert_eq!(s.subtitle.as_deref(), Some("alice"));
        assert_eq!(
            rev(&c, &keys, FieldRef::Password, RevealPurpose::Copy, None).unwrap(),
            PASSWORD
        );
    }

    #[test]
    fn unknown_cipher_type_is_other_and_stays_searchable() {
        let k = SymmetricKey::generate();
        let keys = chain(&k);
        for ty in [6, 7, 8, 42] {
            let c = cipher(
                &k,
                ty,
                json!({ "notes": e(&k, NOTE), "bankAccount": { "x": e(&k, "y") },
                        "login": { "password": e(&k, PASSWORD) },
                        "fields": [{ "type": 1, "name": e(&k, "acct"), "value": e(&k, HIDDEN) }] }),
            );
            let s = summarize(&c, &keys, ACC).unwrap();
            assert_eq!(s.kind, SummaryKind::Other);
            assert_eq!(s.name, "My Item");
            assert_eq!(s.subtitle, None);
            assert!(s.uris.is_empty() && !s.has_password && !s.has_totp);
            assert_eq!(
                s.field_names,
                vec![(0, "acct".to_string(), FieldKind::Hidden)]
            );
            let get = |f| rev(&c, &keys, f, RevealPurpose::Copy, None);
            assert_eq!(get(FieldRef::Notes).unwrap(), NOTE);
            assert_eq!(get(FieldRef::Custom(0)).unwrap(), HIDDEN);
            for f in [FieldRef::Password, FieldRef::Username, FieldRef::CardNumber] {
                assert!(matches!(get(f), Err(Error::Protocol("field not present"))));
            }
        }
    }

    #[test]
    fn errors_do_not_contain_secrets() {
        let k = SymmetricKey::generate();
        let c = login(&k, json!({ "reprompt": 1, "viewPassword": false }));
        let keys = chain(&k);
        let e = reveal(&c, &keys, FieldRef::Password, RevealPurpose::Copy, None).unwrap_err();
        let wrong = chain(&SymmetricKey::generate());
        let e2 = reveal(&c, &wrong, FieldRef::Username, RevealPurpose::Copy, None).unwrap_err();
        for t in [format!("{e} {e:?}"), format!("{e2} {e2:?}")] {
            assert!(!t.contains(PASSWORD) && !t.contains("alice"));
        }
    }

    #[test]
    fn sensitivity_table() {
        use FieldSensitivity::*;
        use IdentityFieldName as N;
        let table: &[(FieldRef, Option<FieldKind>, FieldSensitivity)] = &[
            (FieldRef::Username, None, Plain),
            (FieldRef::Password, None, Password),
            (FieldRef::Totp, None, Password),
            (FieldRef::Notes, None, Secret),
            (FieldRef::CardNumber, None, Secret),
            (FieldRef::CardCode, None, Secret),
            (FieldRef::CardExpiry, None, Plain),
            (FieldRef::SshPrivateKey, None, Secret),
            (FieldRef::SshPublicKey, None, Plain),
            (FieldRef::Uri(0), None, Plain),
            (FieldRef::Custom(0), Some(FieldKind::Text), Plain),
            (FieldRef::Custom(0), Some(FieldKind::Hidden), Password),
            (FieldRef::Custom(0), Some(FieldKind::Boolean), Plain),
            (FieldRef::Custom(0), Some(FieldKind::Linked), Plain),
            (FieldRef::Custom(0), None, Password),
            (FieldRef::IdentityField(N::Ssn), None, Secret),
            (FieldRef::IdentityField(N::PassportNumber), None, Secret),
            (FieldRef::IdentityField(N::LicenseNumber), None, Secret),
        ];
        for (f, k, want) in table {
            assert_eq!(sensitivity(*f, *k), *want, "{f:?} {k:?}");
        }
        for n in [
            N::Title,
            N::FirstName,
            N::MiddleName,
            N::LastName,
            N::Address1,
            N::Address2,
            N::Address3,
            N::City,
            N::State,
            N::PostalCode,
            N::Country,
            N::Company,
            N::Email,
            N::Phone,
            N::Username,
        ] {
            assert_eq!(
                sensitivity(FieldRef::IdentityField(n), None),
                Plain,
                "{n:?}"
            );
        }
    }

    #[test]
    fn grant_is_bound_to_account_and_expires() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let g = RepromptGrant::issue(a, 1000);
        assert!(g.is_valid_for(a, 1000));
        assert!(g.is_valid_for(a, 1000 + REPROMPT_GRANT_TTL_SECS - 1));
        assert!(!g.is_valid_for(a, 1000 + REPROMPT_GRANT_TTL_SECS));
        assert!(!g.is_valid_for(b, 1000));
        assert_eq!(format!("{g:?}"), "RepromptGrant");
    }

    #[test]
    fn grant_debug_is_opaque() {
        assert_eq!(
            format!("{:?}", RepromptGrant::new_for_tests()),
            "RepromptGrant"
        );
    }
}
