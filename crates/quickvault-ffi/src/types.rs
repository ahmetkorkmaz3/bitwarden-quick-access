//! The records and enums the Swift side sees, and their conversions from the core types.

use quickvault_core::account::{AccountInfo, PageMatch as CorePageMatch, SyncOutcome};
use quickvault_core::api::identity::TwoFactorProvider as CoreProvider;
use quickvault_core::api::Region;
use quickvault_core::vault::decrypt::{
    sensitivity, FieldRef, FieldSensitivity, ItemId, ItemSummary, RevealPurpose, SummaryKind,
};
use quickvault_core::vault::model::{FieldKind, IdentityFieldName};
use quickvault_core::vault::search::Context;
use url::Url;
use uuid::Uuid;

use crate::error::VaultError;

/// One item of one account. The ids are UUID text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ItemRef {
    pub account_id: String,
    pub cipher_id: String,
}

impl ItemRef {
    pub(crate) fn from_id(id: ItemId) -> ItemRef {
        ItemRef {
            account_id: id.account.to_string(),
            cipher_id: id.cipher.to_string(),
        }
    }

    /// An id that is not a UUID is `UnknownItem`.
    pub(crate) fn to_id(&self) -> Result<ItemId, VaultError> {
        let account = Uuid::parse_str(&self.account_id).map_err(|_| VaultError::UnknownItem)?;
        let cipher = Uuid::parse_str(&self.cipher_id).map_err(|_| VaultError::UnknownItem)?;
        Ok(ItemId { account, cipher })
    }
}

/// An account id that is not a UUID is `UnknownAccount`.
pub(crate) fn account_uuid(id: &str) -> Result<Uuid, VaultError> {
    Uuid::parse_str(id).map_err(|_| VaultError::UnknownAccount)
}

/// What a UI shows about one account.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountView {
    pub id: String,
    pub email: String,
    /// `"US"`, `"EU"`, or the host name of a self-hosted server.
    pub server_label: String,
    pub unlocked: bool,
}

impl std::fmt::Debug for AccountView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountView")
            .field("id", &self.id)
            .field("email", &"<hidden>")
            .field("server_label", &self.server_label)
            .field("unlocked", &self.unlocked)
            .finish()
    }
}

pub(crate) fn server_label(region: &Region) -> String {
    match region {
        Region::Us => "US".to_string(),
        Region::Eu => "EU".to_string(),
        Region::SelfHosted(url) => url.host_str().unwrap_or("").to_string(),
    }
}

impl From<AccountInfo> for AccountView {
    fn from(a: AccountInfo) -> AccountView {
        AccountView {
            id: a.id.to_string(),
            server_label: server_label(&a.region),
            email: a.email,
            unlocked: a.unlocked,
        }
    }
}

/// The result of one sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SyncReport {
    /// False when the server revision was unchanged and no full sync ran.
    pub changed: bool,
    /// Items that are usable.
    pub items: u32,
    /// Items left out: they did not parse or did not decrypt.
    pub skipped: u32,
    /// Organizations whose key could not be decrypted.
    pub failed_orgs: u32,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl From<SyncOutcome> for SyncReport {
    fn from(o: SyncOutcome) -> SyncReport {
        SyncReport {
            changed: o.changed,
            items: count(o.items),
            skipped: count(o.skipped),
            failed_orgs: count(o.failed_orgs),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ItemKind {
    Login,
    SecureNote,
    Card,
    Identity,
    SshKey,
    /// A type the core does not model: searchable by name, notes and custom fields only.
    Other,
}

impl From<SummaryKind> for ItemKind {
    fn from(k: SummaryKind) -> ItemKind {
        match k {
            SummaryKind::Login => ItemKind::Login,
            SummaryKind::SecureNote => ItemKind::SecureNote,
            SummaryKind::Card => ItemKind::Card,
            SummaryKind::Identity => ItemKind::Identity,
            SummaryKind::SshKey => ItemKind::SshKey,
            SummaryKind::Other => ItemKind::Other,
        }
    }
}

/// One search result row. No secret: the name, the subtitle and the host are the
/// non-secret summary of the item.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemRow {
    pub item: ItemRef,
    /// The email of the item's account.
    pub account_label: String,
    pub kind: ItemKind,
    pub name: String,
    pub subtitle: Option<String>,
    /// The host of the first login URI that has one.
    pub first_host: Option<String>,
    pub favorite: bool,
    pub reprompt: bool,
    pub has_totp: bool,
    /// The item matches the search context (page or app).
    pub context_match: bool,
}

impl std::fmt::Debug for ItemRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemRow")
            .field("item", &self.item)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The host of a URI, also for a URI without a scheme (`example.com/login`).
pub(crate) fn host_of(uri: &str) -> Option<String> {
    let uri = uri.trim();
    let parsed = Url::parse(uri)
        .ok()
        .filter(|u| u.host_str().is_some_and(|h| !h.is_empty()))
        .or_else(|| Url::parse(&format!("https://{uri}")).ok())?;
    parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .map(str::to_string)
}

pub(crate) fn row(s: &ItemSummary, account_label: String) -> ItemRow {
    ItemRow {
        item: ItemRef::from_id(s.id),
        account_label,
        kind: s.kind.into(),
        name: s.name.clone(),
        subtitle: s.subtitle.clone(),
        first_host: s.uris.iter().find_map(|u| host_of(&u.uri)),
        favorite: s.favorite,
        reprompt: s.reprompt,
        has_totp: s.has_totp,
        context_match: false,
    }
}

/// Where the user is: a page URL text, or an app. Every part is optional.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchContext {
    pub url: Option<String>,
    pub app_bundle_id: Option<String>,
    pub app_name: Option<String>,
}

impl std::fmt::Debug for SearchContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchContext").finish_non_exhaustive()
    }
}

impl From<SearchContext> for Context {
    fn from(c: SearchContext) -> Context {
        Context {
            url: c.url.and_then(|u| Url::parse(u.trim()).ok()),
            app_bundle_id: c.app_bundle_id,
            app_name: c.app_name,
        }
    }
}

/// Mirrors the core `PageMatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PageMatch {
    Matches,
    NoMatch,
    NoUris,
    BadUrl,
}

impl From<CorePageMatch> for PageMatch {
    fn from(m: CorePageMatch) -> PageMatch {
        match m {
            CorePageMatch::Matches => PageMatch::Matches,
            CorePageMatch::NoMatch => PageMatch::NoMatch,
            CorePageMatch::NoUris => PageMatch::NoUris,
            CorePageMatch::BadUrl => PageMatch::BadUrl,
        }
    }
}

/// One field of an identity item (mirrors the core `IdentityFieldName`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum IdentityField {
    Title,
    FirstName,
    MiddleName,
    LastName,
    Address1,
    Address2,
    Address3,
    City,
    State,
    PostalCode,
    Country,
    Company,
    Email,
    Phone,
    Ssn,
    Username,
    PassportNumber,
    LicenseNumber,
}

impl From<IdentityFieldName> for IdentityField {
    fn from(n: IdentityFieldName) -> IdentityField {
        use IdentityField as F;
        use IdentityFieldName as N;
        match n {
            N::Title => F::Title,
            N::FirstName => F::FirstName,
            N::MiddleName => F::MiddleName,
            N::LastName => F::LastName,
            N::Address1 => F::Address1,
            N::Address2 => F::Address2,
            N::Address3 => F::Address3,
            N::City => F::City,
            N::State => F::State,
            N::PostalCode => F::PostalCode,
            N::Country => F::Country,
            N::Company => F::Company,
            N::Email => F::Email,
            N::Phone => F::Phone,
            N::Ssn => F::Ssn,
            N::Username => F::Username,
            N::PassportNumber => F::PassportNumber,
            N::LicenseNumber => F::LicenseNumber,
        }
    }
}

impl From<IdentityField> for IdentityFieldName {
    fn from(f: IdentityField) -> IdentityFieldName {
        use IdentityField as F;
        use IdentityFieldName as N;
        match f {
            F::Title => N::Title,
            F::FirstName => N::FirstName,
            F::MiddleName => N::MiddleName,
            F::LastName => N::LastName,
            F::Address1 => N::Address1,
            F::Address2 => N::Address2,
            F::Address3 => N::Address3,
            F::City => N::City,
            F::State => N::State,
            F::PostalCode => N::PostalCode,
            F::Country => N::Country,
            F::Company => N::Company,
            F::Email => N::Email,
            F::Phone => N::Phone,
            F::Ssn => N::Ssn,
            F::Username => N::Username,
            F::PassportNumber => N::PassportNumber,
            F::LicenseNumber => N::LicenseNumber,
        }
    }
}

/// One revealable field of an item: the core `FieldRef`, one to one. A stable key (the
/// Swift side keys revealed values and localized labels by it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FieldKey {
    Username,
    Password,
    /// The TOTP seed (`totp` makes the code).
    Totp,
    Notes,
    CardNumber,
    CardCode,
    CardExpiry,
    IdentityField {
        name: IdentityField,
    },
    SshPrivateKey,
    SshPublicKey,
    Custom {
        index: u32,
    },
    Uri {
        index: u32,
    },
}

impl From<FieldRef> for FieldKey {
    fn from(f: FieldRef) -> FieldKey {
        match f {
            FieldRef::Username => FieldKey::Username,
            FieldRef::Password => FieldKey::Password,
            FieldRef::Totp => FieldKey::Totp,
            FieldRef::Notes => FieldKey::Notes,
            FieldRef::CardNumber => FieldKey::CardNumber,
            FieldRef::CardCode => FieldKey::CardCode,
            FieldRef::CardExpiry => FieldKey::CardExpiry,
            FieldRef::IdentityField(n) => FieldKey::IdentityField { name: n.into() },
            FieldRef::SshPrivateKey => FieldKey::SshPrivateKey,
            FieldRef::SshPublicKey => FieldKey::SshPublicKey,
            FieldRef::Custom(i) => FieldKey::Custom { index: count(i) },
            FieldRef::Uri(i) => FieldKey::Uri { index: count(i) },
        }
    }
}

impl From<FieldKey> for FieldRef {
    fn from(f: FieldKey) -> FieldRef {
        let index = |i: u32| usize::try_from(i).unwrap_or(usize::MAX);
        match f {
            FieldKey::Username => FieldRef::Username,
            FieldKey::Password => FieldRef::Password,
            FieldKey::Totp => FieldRef::Totp,
            FieldKey::Notes => FieldRef::Notes,
            FieldKey::CardNumber => FieldRef::CardNumber,
            FieldKey::CardCode => FieldRef::CardCode,
            FieldKey::CardExpiry => FieldRef::CardExpiry,
            FieldKey::IdentityField { name } => FieldRef::IdentityField(name.into()),
            FieldKey::SshPrivateKey => FieldRef::SshPrivateKey,
            FieldKey::SshPublicKey => FieldRef::SshPublicKey,
            FieldKey::Custom { index: i } => FieldRef::Custom(index(i)),
            FieldKey::Uri { index: i } => FieldRef::Uri(index(i)),
        }
    }
}

/// How a field is guarded (the core `FieldSensitivity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Sensitivity {
    /// Never guarded.
    Plain,
    /// Needs the master password again when the item has reprompt.
    Secret,
    /// Like `Secret`; when the item does not allow viewing the password it can only be filled.
    Password,
}

impl From<FieldSensitivity> for Sensitivity {
    fn from(s: FieldSensitivity) -> Sensitivity {
        match s {
            FieldSensitivity::Plain => Sensitivity::Plain,
            FieldSensitivity::Secret => Sensitivity::Secret,
            FieldSensitivity::Password => Sensitivity::Password,
        }
    }
}

/// Why a field is revealed (the core `RevealPurpose`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Purpose {
    Display,
    Copy,
    Fill,
}

impl From<Purpose> for RevealPurpose {
    fn from(p: Purpose) -> RevealPurpose {
        match p {
            Purpose::Display => RevealPurpose::Display,
            Purpose::Copy => RevealPurpose::Copy,
            Purpose::Fill => RevealPurpose::Fill,
        }
    }
}

/// One field of the detail view. `label` is an English display label (the Swift side may
/// localize it by `field`); a custom field's label is its name.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct FieldView {
    pub field: FieldKey,
    pub label: String,
    pub sensitivity: Sensitivity,
    /// False for a password-like field of an item that does not allow viewing the
    /// password ("hide password"): it can only be filled.
    pub copyable: bool,
}

impl std::fmt::Debug for FieldView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FieldView")
            .field("field", &self.field)
            .field("sensitivity", &self.sensitivity)
            .field("copyable", &self.copyable)
            .finish_non_exhaustive()
    }
}

/// One login URI of an item.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct UriView {
    /// `FieldKey::Uri { index }` reveals this URI.
    pub index: u32,
    pub uri: String,
    pub host: Option<String>,
}

impl std::fmt::Debug for UriView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UriView")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

/// The detail view of one item: its row, its URIs and its fields in display order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemDetail {
    pub row: ItemRow,
    pub uris: Vec<UriView>,
    pub fields: Vec<FieldView>,
    pub view_password: bool,
}

/// The English label of a field (not for custom fields: they use their name).
pub(crate) fn label(field: FieldRef) -> &'static str {
    use IdentityFieldName as N;
    match field {
        FieldRef::Username => "Username",
        FieldRef::Password => "Password",
        FieldRef::Totp => "Verification code (TOTP)",
        FieldRef::Notes => "Notes",
        FieldRef::CardNumber => "Number",
        FieldRef::CardCode => "Security code",
        FieldRef::CardExpiry => "Expiration",
        FieldRef::IdentityField(n) => match n {
            N::Title => "Title",
            N::FirstName => "First name",
            N::MiddleName => "Middle name",
            N::LastName => "Last name",
            N::Address1 => "Address 1",
            N::Address2 => "Address 2",
            N::Address3 => "Address 3",
            N::City => "City / Town",
            N::State => "State / Province",
            N::PostalCode => "Zip / Postal code",
            N::Country => "Country",
            N::Company => "Company",
            N::Email => "Email",
            N::Phone => "Phone",
            N::Ssn => "Social Security number",
            N::Username => "Username",
            N::PassportNumber => "Passport number",
            N::LicenseNumber => "License number",
        },
        FieldRef::SshPrivateKey => "Private key",
        FieldRef::SshPublicKey => "Public key",
        FieldRef::Custom(_) => "Custom field",
        FieldRef::Uri(_) => "Website",
    }
}

fn view(s: &ItemSummary, field: FieldRef, custom: Option<(&str, FieldKind)>) -> FieldView {
    let sens = sensitivity(field, custom.map(|(_, k)| k));
    let label = match custom {
        Some((name, _)) if !name.trim().is_empty() => name.to_string(),
        _ => label(field).to_string(),
    };
    FieldView {
        field: field.into(),
        label,
        sensitivity: sens.into(),
        copyable: !(sens == FieldSensitivity::Password && !s.view_password),
    }
}

/// The fields of an item in the order a user expects in a detail view:
/// - login: username, password, TOTP, URIs, notes, custom fields
/// - card: number, expiry, code (the cardholder and brand are in the subtitle), notes, custom
/// - identity: the identity fields that have a value (`IdentityFieldName::ALL` order),
///   notes, custom
/// - SSH key: public key, private key (the fingerprint is the subtitle), notes, custom
/// - secure note and other types: notes, custom
pub(crate) fn fields(s: &ItemSummary) -> Vec<FieldView> {
    let mut out = Vec::new();
    let mut push = |f: FieldRef| out.push(view(s, f, None));
    match s.kind {
        SummaryKind::Login => {
            if s.subtitle.is_some() {
                push(FieldRef::Username);
            }
            if s.has_password {
                push(FieldRef::Password);
            }
            if s.has_totp {
                push(FieldRef::Totp);
            }
            for u in &s.uris {
                push(FieldRef::Uri(u.index));
            }
        }
        SummaryKind::Card => {
            for &f in &s.card_fields {
                push(f);
            }
        }
        SummaryKind::Identity => {
            for &n in &s.identity_fields {
                push(FieldRef::IdentityField(n));
            }
        }
        SummaryKind::SshKey => {
            push(FieldRef::SshPublicKey);
            if s.has_ssh_private_key {
                push(FieldRef::SshPrivateKey);
            }
        }
        SummaryKind::SecureNote | SummaryKind::Other => {}
    }
    if s.has_notes {
        push(FieldRef::Notes);
    }
    for (index, name, kind) in &s.field_names {
        out.push(view(s, FieldRef::Custom(*index), Some((name, *kind))));
    }
    out
}

pub(crate) fn detail(s: &ItemSummary, account_label: String) -> ItemDetail {
    ItemDetail {
        row: row(s, account_label),
        uris: s
            .uris
            .iter()
            .map(|u| UriView {
                index: count(u.index),
                uri: u.uri.clone(),
                host: host_of(&u.uri),
            })
            .collect(),
        fields: fields(s),
        view_password: s.view_password,
    }
}

/// A TOTP code and the seconds it stays valid.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct TotpCode {
    pub code: String,
    pub seconds_left: u32,
}

impl std::fmt::Debug for TotpCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TotpCode")
            .field("seconds_left", &self.seconds_left)
            .finish_non_exhaustive()
    }
}

/// An account the idle timer handled: locked, and with `log_out` its session cleared too
/// (the next sync is `SessionExpired`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TimedOut {
    pub account_id: String,
    pub log_out: bool,
}

/// The server of a new login.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ServerChoice {
    Us,
    Eu,
    /// The base address of a self-hosted server (`https://`, or `http://` on loopback).
    SelfHosted {
        url: String,
    },
}

impl ServerChoice {
    /// An address that does not parse is `InsecureServerUrl` (the user typed it; there is
    /// nothing safe to connect to).
    pub(crate) fn region(&self) -> Result<Region, VaultError> {
        Ok(match self {
            ServerChoice::Us => Region::Us,
            ServerChoice::Eu => Region::Eu,
            ServerChoice::SelfHosted { url } => Region::SelfHosted(
                Url::parse(url.trim()).map_err(|_| VaultError::InsecureServerUrl)?,
            ),
        })
    }
}

/// A second-factor provider (the core `TwoFactorProvider`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum TwoFactorProvider {
    Authenticator,
    Email,
    Duo,
    YubiKey,
    OrganizationDuo,
    WebAuthn,
    Other { id: u8 },
}

impl From<CoreProvider> for TwoFactorProvider {
    fn from(p: CoreProvider) -> TwoFactorProvider {
        match p {
            CoreProvider::Authenticator => TwoFactorProvider::Authenticator,
            CoreProvider::Email => TwoFactorProvider::Email,
            CoreProvider::Duo => TwoFactorProvider::Duo,
            CoreProvider::YubiKey => TwoFactorProvider::YubiKey,
            CoreProvider::OrganizationDuo => TwoFactorProvider::OrganizationDuo,
            CoreProvider::WebAuthn => TwoFactorProvider::WebAuthn,
            CoreProvider::Other(id) => TwoFactorProvider::Other { id },
        }
    }
}

impl From<TwoFactorProvider> for CoreProvider {
    fn from(p: TwoFactorProvider) -> CoreProvider {
        match p {
            TwoFactorProvider::Authenticator => CoreProvider::Authenticator,
            TwoFactorProvider::Email => CoreProvider::Email,
            TwoFactorProvider::Duo => CoreProvider::Duo,
            TwoFactorProvider::YubiKey => CoreProvider::YubiKey,
            TwoFactorProvider::OrganizationDuo => CoreProvider::OrganizationDuo,
            TwoFactorProvider::WebAuthn => CoreProvider::WebAuthn,
            TwoFactorProvider::Other { id } => CoreProvider::Other(id),
        }
    }
}

/// What the login asks the user for next (the core `LoginStep`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LoginStep {
    /// A second factor. `providers` holds only the supported ones, in server order. With
    /// `email_sent_by_server` the server already mailed a code: do not call
    /// `send_email_code` before the first prompt. With `self_hosted_webauthn` the
    /// security-key result passes through bitwarden.com: ask the user's consent first.
    NeedsTwoFactor {
        providers: Vec<TwoFactorProvider>,
        email_sent_by_server: bool,
        self_hosted_webauthn: bool,
    },
    NeedsNewDeviceCode,
    NeedsMasterPassword,
    /// Logged in: call `finish` (a new account) or `Vault::resume_session`.
    Done,
}

impl From<quickvault_core::account::LoginStep> for LoginStep {
    fn from(s: quickvault_core::account::LoginStep) -> LoginStep {
        use quickvault_core::account::LoginStep as S;
        match s {
            S::NeedsTwoFactor {
                providers,
                email_sent_by_server,
                self_hosted_webauthn,
            } => LoginStep::NeedsTwoFactor {
                providers: providers.into_iter().map(Into::into).collect(),
                email_sent_by_server,
                self_hosted_webauthn,
            },
            S::NeedsNewDeviceCode => LoginStep::NeedsNewDeviceCode,
            S::NeedsMasterPassword => LoginStep::NeedsMasterPassword,
            S::Done => LoginStep::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_key_round_trips_every_field_ref() {
        let mut all = vec![
            FieldRef::Username,
            FieldRef::Password,
            FieldRef::Totp,
            FieldRef::Notes,
            FieldRef::CardNumber,
            FieldRef::CardCode,
            FieldRef::CardExpiry,
            FieldRef::SshPrivateKey,
            FieldRef::SshPublicKey,
            FieldRef::Custom(0),
            FieldRef::Custom(7),
            FieldRef::Uri(0),
            FieldRef::Uri(3),
        ];
        all.extend(IdentityFieldName::ALL.map(FieldRef::IdentityField));
        let mut keys = std::collections::HashSet::new();
        for f in all.iter().copied() {
            let key = FieldKey::from(f);
            assert_eq!(FieldRef::from(key), f, "{f:?}");
            // Distinct refs stay distinct keys.
            assert!(keys.insert(key), "{f:?}");
        }
        assert_eq!(keys.len(), 13 + 18);
    }

    #[test]
    fn server_labels() {
        assert_eq!(server_label(&Region::Us), "US");
        assert_eq!(server_label(&Region::Eu), "EU");
        let url = Url::parse("https://vault.example.org/base/").unwrap();
        assert_eq!(server_label(&Region::SelfHosted(url)), "vault.example.org");
    }

    #[test]
    fn hosts_with_and_without_scheme() {
        assert_eq!(
            host_of("https://github.com/login").as_deref(),
            Some("github.com")
        );
        assert_eq!(host_of("example.com/path").as_deref(), Some("example.com"));
        assert_eq!(host_of("").as_deref(), None);
    }
}
