//! Typed, still encrypted view of a cipher's type specific data.
//!
//! Numeric values and JSON field names come from bitwarden/server at commit
//! 1115778cd68190375a909d700483ba70c0d7e9bd:
//! - `src/Core/Vault/Enums/CipherType.cs` (Login=1, SecureNote=2, Card=3, Identity=4, SSHKey=5;
//!   6 to 8 exist on the server but are not supported here, so they are `Protocol` errors)
//! - `src/Core/Vault/Enums/FieldType.cs` (Text=0, Hidden=1, Boolean=2, Linked=3)
//! - `src/Core/Enums/UriMatchType.cs` (Domain=0, Host=1, StartsWith=2, Exact=3,
//!   RegularExpression=4, Never=5)
//! - `src/Api/Vault/Models/Cipher{Login,Card,Identity,SSHKey,Field}Model.cs` (JSON names;
//!   the SSH fingerprint is `KeyFingerprint` there)
//!
//! Every EncString that does not parse becomes `None`. It never fails the cipher.

use std::fmt;

use serde_json::Value;

use crate::api::sync::CipherRaw;
use crate::crypto::EncString;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UriMatchType {
    Domain,
    Host,
    StartsWith,
    Exact,
    RegularExpression,
    Never,
}

impl UriMatchType {
    fn from_u64(n: u64) -> Option<Self> {
        Some(match n {
            0 => Self::Domain,
            1 => Self::Host,
            2 => Self::StartsWith,
            3 => Self::Exact,
            4 => Self::RegularExpression,
            5 => Self::Never,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Hidden,
    Boolean,
    Linked,
}

impl FieldKind {
    fn from_u64(n: u64) -> Option<Self> {
        Some(match n {
            0 => Self::Text,
            1 => Self::Hidden,
            2 => Self::Boolean,
            3 => Self::Linked,
            _ => return None,
        })
    }
}

/// Debug that shows only which fields are present, never their contents.
macro_rules! presence_debug {
    ($t:ident { $($f:ident),* }) => {
        impl fmt::Debug for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($t))
                    $(.field(stringify!($f), &self.$f.is_some()))*
                    .finish()
            }
        }
    };
}

#[derive(Clone)]
pub struct UriEnc {
    pub uri: Option<EncString>,
    pub match_type: Option<UriMatchType>,
}

impl fmt::Debug for UriEnc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UriEnc")
            .field("uri", &self.uri.is_some())
            .field("match_type", &self.match_type)
            .finish()
    }
}

#[derive(Clone)]
pub struct LoginEnc {
    pub username: Option<EncString>,
    pub password: Option<EncString>,
    pub totp: Option<EncString>,
    pub uris: Vec<UriEnc>,
}

impl fmt::Debug for LoginEnc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginEnc")
            .field("username", &self.username.is_some())
            .field("password", &self.password.is_some())
            .field("totp", &self.totp.is_some())
            .field("uris", &self.uris.len())
            .finish()
    }
}

#[derive(Clone)]
pub struct CardEnc {
    pub cardholder_name: Option<EncString>,
    pub brand: Option<EncString>,
    pub number: Option<EncString>,
    pub exp_month: Option<EncString>,
    pub exp_year: Option<EncString>,
    pub code: Option<EncString>,
}
presence_debug!(CardEnc {
    cardholder_name,
    brand,
    number,
    exp_month,
    exp_year,
    code
});

#[derive(Clone)]
pub struct IdentityEnc {
    pub title: Option<EncString>,
    pub first_name: Option<EncString>,
    pub middle_name: Option<EncString>,
    pub last_name: Option<EncString>,
    pub address1: Option<EncString>,
    pub address2: Option<EncString>,
    pub address3: Option<EncString>,
    pub city: Option<EncString>,
    pub state: Option<EncString>,
    pub postal_code: Option<EncString>,
    pub country: Option<EncString>,
    pub company: Option<EncString>,
    pub email: Option<EncString>,
    pub phone: Option<EncString>,
    pub ssn: Option<EncString>,
    pub username: Option<EncString>,
    pub passport_number: Option<EncString>,
    pub license_number: Option<EncString>,
}
presence_debug!(IdentityEnc {
    title,
    first_name,
    middle_name,
    last_name,
    address1,
    address2,
    address3,
    city,
    state,
    postal_code,
    country,
    company,
    email,
    phone,
    ssn,
    username,
    passport_number,
    license_number
});

/// Names one field of an identity item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdentityFieldName {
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

impl IdentityFieldName {
    /// Every identity field, in declaration order (the order a summary lists them).
    pub const ALL: [IdentityFieldName; 18] = {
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

    /// The place of a variant in `ALL`. The match is exhaustive: a new variant does not
    /// compile until it gets a place here, and the check below then needs it in `ALL`.
    pub(crate) const fn position(self) -> usize {
        use IdentityFieldName as N;
        match self {
            N::Title => 0,
            N::FirstName => 1,
            N::MiddleName => 2,
            N::LastName => 3,
            N::Address1 => 4,
            N::Address2 => 5,
            N::Address3 => 6,
            N::City => 7,
            N::State => 8,
            N::PostalCode => 9,
            N::Country => 10,
            N::Company => 11,
            N::Email => 12,
            N::Phone => 13,
            N::Ssn => 14,
            N::Username => 15,
            N::PassportNumber => 16,
            N::LicenseNumber => 17,
        }
    }

    /// True when `ALL` holds every variant once, in `position` order.
    pub(crate) const fn all_is_complete() -> bool {
        let mut i = 0;
        while i < Self::ALL.len() {
            if Self::ALL[i].position() != i {
                return false;
            }
            i += 1;
        }
        true
    }
}

// Compile-time check: a build with an incomplete or reordered `ALL` fails here.
const _: () = assert!(IdentityFieldName::all_is_complete());

impl IdentityEnc {
    /// The encrypted value of one identity field, if present.
    pub fn get(&self, name: IdentityFieldName) -> Option<&EncString> {
        use IdentityFieldName as N;
        match name {
            N::Title => &self.title,
            N::FirstName => &self.first_name,
            N::MiddleName => &self.middle_name,
            N::LastName => &self.last_name,
            N::Address1 => &self.address1,
            N::Address2 => &self.address2,
            N::Address3 => &self.address3,
            N::City => &self.city,
            N::State => &self.state,
            N::PostalCode => &self.postal_code,
            N::Country => &self.country,
            N::Company => &self.company,
            N::Email => &self.email,
            N::Phone => &self.phone,
            N::Ssn => &self.ssn,
            N::Username => &self.username,
            N::PassportNumber => &self.passport_number,
            N::LicenseNumber => &self.license_number,
        }
        .as_ref()
    }
}

#[derive(Clone)]
pub struct SshKeyEnc {
    pub private_key: Option<EncString>,
    pub public_key: Option<EncString>,
    pub fingerprint: Option<EncString>,
}
presence_debug!(SshKeyEnc {
    private_key,
    public_key,
    fingerprint
});

#[derive(Clone)]
pub struct FieldEnc {
    pub name: Option<EncString>,
    pub value: Option<EncString>,
    pub kind: FieldKind,
    pub linked_id: Option<u32>,
}

impl fmt::Debug for FieldEnc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldEnc")
            .field("name", &self.name.is_some())
            .field("value", &self.value.is_some())
            .field("kind", &self.kind)
            .field("linked_id", &self.linked_id)
            .finish()
    }
}

// Short lived value, parsed per cipher on demand; boxing would only change the public shape.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum CipherKind {
    Login(LoginEnc),
    SecureNote,
    Card(CardEnc),
    Identity(IdentityEnc),
    SshKey(SshKeyEnc),
}

/// Looks up the first of `names` that is present and not null.
fn get<'a>(v: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let o = v.as_object()?;
    names
        .iter()
        .find_map(|n| o.get(*n))
        .filter(|v| !v.is_null())
}

/// Looks up `camel` or its PascalCase spelling.
fn field<'a>(v: &'a Value, camel: &str) -> Option<&'a Value> {
    let mut pascal = camel.to_string();
    pascal[..1].make_ascii_uppercase();
    get(v, &[camel, &pascal])
}

fn enc(v: &Value, camel: &str) -> Option<EncString> {
    field(v, camel)?.as_str()?.parse().ok()
}

fn section(v: &Option<Value>) -> Value {
    v.clone().unwrap_or(Value::Null)
}

/// Parses the type specific part of a cipher. Unknown type: `Error::Protocol`.
pub fn parse_kind(raw: &CipherRaw) -> Result<CipherKind> {
    Ok(match raw.r#type {
        1 => {
            let l = section(&raw.login);
            let uris = field(&l, "uris")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|u| UriEnc {
                            uri: enc(u, "uri"),
                            match_type: field(u, "match")
                                .and_then(Value::as_u64)
                                .and_then(UriMatchType::from_u64),
                        })
                        .collect()
                })
                .unwrap_or_default();
            CipherKind::Login(LoginEnc {
                username: enc(&l, "username"),
                password: enc(&l, "password"),
                totp: enc(&l, "totp"),
                uris,
            })
        }
        2 => CipherKind::SecureNote,
        3 => {
            let c = section(&raw.card);
            CipherKind::Card(CardEnc {
                cardholder_name: enc(&c, "cardholderName"),
                brand: enc(&c, "brand"),
                number: enc(&c, "number"),
                exp_month: enc(&c, "expMonth"),
                exp_year: enc(&c, "expYear"),
                code: enc(&c, "code"),
            })
        }
        4 => {
            let i = section(&raw.identity);
            // The server property is `SSN`, which camelCase serializes as `ssn`.
            let ssn = get(&i, &["ssn", "SSN", "Ssn"])
                .and_then(Value::as_str)
                .and_then(|s| s.parse().ok());
            CipherKind::Identity(IdentityEnc {
                title: enc(&i, "title"),
                first_name: enc(&i, "firstName"),
                middle_name: enc(&i, "middleName"),
                last_name: enc(&i, "lastName"),
                address1: enc(&i, "address1"),
                address2: enc(&i, "address2"),
                address3: enc(&i, "address3"),
                city: enc(&i, "city"),
                state: enc(&i, "state"),
                postal_code: enc(&i, "postalCode"),
                country: enc(&i, "country"),
                company: enc(&i, "company"),
                email: enc(&i, "email"),
                phone: enc(&i, "phone"),
                ssn,
                username: enc(&i, "username"),
                passport_number: enc(&i, "passportNumber"),
                license_number: enc(&i, "licenseNumber"),
            })
        }
        5 => {
            let s = section(&raw.ssh_key);
            CipherKind::SshKey(SshKeyEnc {
                private_key: enc(&s, "privateKey"),
                public_key: enc(&s, "publicKey"),
                fingerprint: enc(&s, "keyFingerprint").or_else(|| enc(&s, "fingerprint")),
            })
        }
        _ => return Err(Error::Protocol("unknown cipher type")),
    })
}

/// Parses the custom fields. An entry that is not an object, or has an unknown field type,
/// is skipped. A name or value that does not parse becomes `None`.
pub fn parse_fields(raw: &CipherRaw) -> Vec<FieldEnc> {
    let Some(arr) = raw.fields.as_ref().and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|f| {
            let kind = field(f, "type")
                .and_then(Value::as_u64)
                .and_then(FieldKind::from_u64)?;
            Some(FieldEnc {
                name: enc(f, "name"),
                value: enc(f, "value"),
                kind,
                linked_id: field(f, "linkedId")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::sync::CipherRaw;
    use crate::crypto::{EncString, SymmetricKey};
    use serde_json::{json, Value};

    fn e(k: &SymmetricKey, s: &str) -> String {
        EncString::encrypt(s.as_bytes(), k).to_string()
    }
    fn dec(k: &SymmetricKey, v: &Option<EncString>) -> String {
        v.as_ref()
            .unwrap()
            .decrypt_to_string(k)
            .unwrap()
            .to_string()
    }
    fn raw(k: &SymmetricKey, ty: u8, extra: Value) -> CipherRaw {
        let mut v = json!({
            "id": "99999999-0000-0000-0000-000000000009",
            "type": ty,
            "name": e(k, "n"),
        });
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn login_with_uris_and_match_types_parses() {
        let k = SymmetricKey::generate();
        // camelCase
        let c = raw(
            &k,
            1,
            json!({"login": {
            "username": e(&k, "u"), "password": e(&k, "p"), "totp": e(&k, "t"),
            "uris": [
                {"uri": e(&k, "https://a"), "match": 0},
                {"uri": e(&k, "https://b"), "match": 1},
                {"uri": e(&k, "https://c"), "match": 2},
                {"uri": e(&k, "https://d"), "match": 3},
                {"uri": e(&k, "https://e"), "match": 4},
                {"uri": e(&k, "https://f"), "match": 5},
                {"uri": e(&k, "https://g"), "match": null},
                {"uri": e(&k, "https://h"), "match": 99},
            ]}}),
        );
        let CipherKind::Login(l) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert_eq!(dec(&k, &l.username), "u");
        assert_eq!(dec(&k, &l.password), "p");
        assert_eq!(dec(&k, &l.totp), "t");
        let m: Vec<_> = l.uris.iter().map(|u| u.match_type).collect();
        use UriMatchType::*;
        assert_eq!(
            m,
            vec![
                Some(Domain),
                Some(Host),
                Some(StartsWith),
                Some(Exact),
                Some(RegularExpression),
                Some(Never),
                None,
                None
            ]
        );
        assert_eq!(dec(&k, &l.uris[3].uri), "https://d");
        // PascalCase
        let c = raw(
            &k,
            1,
            json!({"Login": {
            "Username": e(&k, "U"), "Uris": [{"Uri": e(&k, "x"), "Match": 3}]}}),
        );
        let CipherKind::Login(l) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert_eq!(dec(&k, &l.username), "U");
        assert!(l.password.is_none());
        assert_eq!(l.uris[0].match_type, Some(Exact));
    }

    #[test]
    fn identity_field_all_lists_every_variant_once() {
        assert!(IdentityFieldName::all_is_complete());
        for (i, n) in IdentityFieldName::ALL.into_iter().enumerate() {
            assert_eq!(n.position(), i, "{n:?}");
        }
    }

    #[test]
    fn card_parses() {
        let k = SymmetricKey::generate();
        let c = raw(
            &k,
            3,
            json!({"card": {
            "cardholderName": e(&k, "N"), "brand": e(&k, "Visa"), "number": e(&k, "4111"),
            "expMonth": e(&k, "01"), "expYear": e(&k, "2030"), "code": e(&k, "123")}}),
        );
        let CipherKind::Card(c) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert_eq!(dec(&k, &c.cardholder_name), "N");
        assert_eq!(dec(&k, &c.brand), "Visa");
        assert_eq!(dec(&k, &c.number), "4111");
        assert_eq!(dec(&k, &c.exp_month), "01");
        assert_eq!(dec(&k, &c.exp_year), "2030");
        assert_eq!(dec(&k, &c.code), "123");
    }

    #[test]
    fn identity_parses() {
        let k = SymmetricKey::generate();
        let c = raw(
            &k,
            4,
            json!({"identity": {
            "title": e(&k, "Mr"), "firstName": e(&k, "F"), "middleName": e(&k, "M"),
            "lastName": e(&k, "L"), "address1": e(&k, "a1"), "address2": e(&k, "a2"),
            "address3": e(&k, "a3"), "city": e(&k, "c"), "state": e(&k, "s"),
            "postalCode": e(&k, "pc"), "country": e(&k, "co"), "company": e(&k, "cm"),
            "email": e(&k, "em"), "phone": e(&k, "ph"), "ssn": e(&k, "ss"),
            "username": e(&k, "us"), "passportNumber": e(&k, "pn"),
            "licenseNumber": e(&k, "ln")}}),
        );
        let CipherKind::Identity(i) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert_eq!(dec(&k, &i.title), "Mr");
        assert_eq!(dec(&k, &i.first_name), "F");
        assert_eq!(dec(&k, &i.middle_name), "M");
        assert_eq!(dec(&k, &i.last_name), "L");
        assert_eq!(dec(&k, &i.address1), "a1");
        assert_eq!(dec(&k, &i.address2), "a2");
        assert_eq!(dec(&k, &i.address3), "a3");
        assert_eq!(dec(&k, &i.city), "c");
        assert_eq!(dec(&k, &i.state), "s");
        assert_eq!(dec(&k, &i.postal_code), "pc");
        assert_eq!(dec(&k, &i.country), "co");
        assert_eq!(dec(&k, &i.company), "cm");
        assert_eq!(dec(&k, &i.email), "em");
        assert_eq!(dec(&k, &i.phone), "ph");
        assert_eq!(dec(&k, &i.ssn), "ss");
        assert_eq!(dec(&k, &i.username), "us");
        assert_eq!(dec(&k, &i.passport_number), "pn");
        assert_eq!(dec(&k, &i.license_number), "ln");
        // The server's PascalCase SSN spelling.
        let c = raw(&k, 4, json!({"Identity": {"SSN": e(&k, "S2")}}));
        let CipherKind::Identity(i) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert_eq!(dec(&k, &i.ssn), "S2");
    }

    #[test]
    fn secure_note_parses() {
        let k = SymmetricKey::generate();
        let c = raw(&k, 2, json!({"secureNote": {"type": 0}}));
        assert!(matches!(parse_kind(&c).unwrap(), CipherKind::SecureNote));
    }

    #[test]
    fn ssh_key_parses() {
        let k = SymmetricKey::generate();
        let c = raw(
            &k,
            5,
            json!({"sshKey": {
            "privateKey": e(&k, "priv"), "publicKey": e(&k, "pub"),
            "keyFingerprint": e(&k, "fp")}}),
        );
        let CipherKind::SshKey(s) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert_eq!(dec(&k, &s.private_key), "priv");
        assert_eq!(dec(&k, &s.public_key), "pub");
        assert_eq!(dec(&k, &s.fingerprint), "fp");
    }

    #[test]
    fn custom_fields_with_all_kinds_parse() {
        let k = SymmetricKey::generate();
        let c = raw(
            &k,
            1,
            json!({"fields": [
                {"type": 0, "name": e(&k, "a"), "value": e(&k, "1")},
                {"type": 1, "name": e(&k, "b"), "value": e(&k, "2")},
                {"type": 2, "name": e(&k, "c"), "value": e(&k, "true")},
                {"type": 3, "name": e(&k, "d"), "value": null, "linkedId": 100},
                {"Type": 0, "Name": e(&k, "P"), "Value": e(&k, "pv")},
            ]}),
        );
        let f = parse_fields(&c);
        let kinds: Vec<_> = f.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            vec![
                FieldKind::Text,
                FieldKind::Hidden,
                FieldKind::Boolean,
                FieldKind::Linked,
                FieldKind::Text
            ]
        );
        assert_eq!(dec(&k, &f[1].value), "2");
        assert!(f[3].value.is_none());
        assert_eq!(f[3].linked_id, Some(100));
        assert_eq!(dec(&k, &f[4].name), "P");
    }

    #[test]
    fn bad_field_value_becomes_none_not_error() {
        let k = SymmetricKey::generate();
        let c = raw(
            &k,
            1,
            json!({
            "login": {"username": "garbage", "password": e(&k, "p")},
            "fields": [
                {"type": 0, "name": e(&k, "a"), "value": "garbage"},
                "not an object",
                {"type": 77, "name": e(&k, "x")},
            ]}),
        );
        let CipherKind::Login(l) = parse_kind(&c).unwrap() else {
            panic!()
        };
        assert!(l.username.is_none());
        assert_eq!(dec(&k, &l.password), "p");
        let f = parse_fields(&c);
        assert_eq!(f.len(), 1);
        assert!(f[0].value.is_none());
        assert_eq!(dec(&k, &f[0].name), "a");
    }

    #[test]
    fn unknown_cipher_type_is_protocol_error() {
        let k = SymmetricKey::generate();
        for t in [0u8, 6, 200] {
            let c = raw(&k, t, json!({}));
            assert!(matches!(
                parse_kind(&c),
                Err(crate::Error::Protocol("unknown cipher type"))
            ));
        }
    }

    #[test]
    fn notes_favorite_folder_parse() {
        let k = SymmetricKey::generate();
        let c = raw(
            &k,
            1,
            json!({
            "notes": e(&k, "memo"), "favorite": true,
            "folderId": "aaaaaaaa-0000-0000-0000-000000000001"}),
        );
        assert_eq!(dec(&k, &c.notes), "memo");
        assert!(c.favorite);
        assert_eq!(
            c.folder_id,
            Some("aaaaaaaa-0000-0000-0000-000000000001".parse().unwrap())
        );
        let c = raw(&k, 1, json!({"notes": "garbage", "folderId": "nope"}));
        assert!(c.notes.is_none() && !c.favorite && c.folder_id.is_none());
        let c = raw(&k, 1, json!({"Notes": null, "Favorite": true}));
        assert!(c.notes.is_none() && c.favorite);
    }

    #[test]
    fn debug_does_not_print_contents() {
        let k = SymmetricKey::generate();
        let s = e(&k, "secret");
        let c = raw(&k, 1, json!({"login": {"password": s.clone()}}));
        let d = format!("{:?}", parse_kind(&c).unwrap());
        assert!(!d.contains(&s));
    }
}
