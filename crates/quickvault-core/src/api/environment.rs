use url::{Host, Url};

use crate::{Error, Result};

/// Which Bitwarden server the user chose.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "RegionRepr", into = "RegionRepr")]
pub enum Region {
    Us,
    Eu,
    SelfHosted(Url),
}

/// Stable on-disk shape of `Region`: `{"kind":"us"}`, `{"kind":"self_hosted","url":"..."}`.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RegionRepr {
    Us,
    Eu,
    SelfHosted { url: Url },
}

impl From<RegionRepr> for Region {
    fn from(r: RegionRepr) -> Region {
        match r {
            RegionRepr::Us => Region::Us,
            RegionRepr::Eu => Region::Eu,
            RegionRepr::SelfHosted { url } => Region::SelfHosted(url),
        }
    }
}

impl From<Region> for RegionRepr {
    fn from(r: Region) -> RegionRepr {
        match r {
            Region::Us => RegionRepr::Us,
            Region::Eu => RegionRepr::Eu,
            Region::SelfHosted(url) => RegionRepr::SelfHosted { url },
        }
    }
}

/// Base URLs of one Bitwarden server. All URLs end with `/` so `Url::join` appends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub api: Url,
    pub identity: Url,
    pub web_vault: Url,
}

impl Environment {
    /// Builds the URLs of `r`. A self-hosted URL must be `https`, or `http` on a loopback
    /// host (`localhost`, `127.0.0.0/8`, `::1`), and must not carry a user name or
    /// password. Otherwise the result is `Error::InsecureServerUrl`.
    pub fn from_region(r: &Region) -> Result<Environment> {
        Ok(match r {
            Region::Us => Self::fixed("bitwarden.com"),
            Region::Eu => Self::fixed("bitwarden.eu"),
            Region::SelfHosted(base) => {
                if !base.username().is_empty() || base.password().is_some() {
                    return Err(Error::InsecureServerUrl);
                }
                match base.scheme() {
                    "https" => {}
                    "http" if is_loopback(base) => {}
                    _ => return Err(Error::InsecureServerUrl),
                }
                let trimmed = base.path().trim_end_matches('/').to_string();
                let with_path = |suffix: &str| {
                    let mut u = base.clone();
                    u.set_query(None);
                    u.set_fragment(None);
                    u.set_path(&format!("{trimmed}/{suffix}"));
                    u
                };
                Environment {
                    api: with_path("api/"),
                    identity: with_path("identity/"),
                    web_vault: with_path(""),
                }
            }
        })
    }

    fn fixed(domain: &str) -> Environment {
        let parse = |sub: &str| {
            Url::parse(&format!("https://{sub}.{domain}/")).expect("static URL is valid")
        };
        Environment {
            api: parse("api"),
            identity: parse("identity"),
            web_vault: parse("vault"),
        }
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_and_eu_urls() {
        let us = Environment::from_region(&Region::Us).unwrap();
        assert_eq!(
            us.identity.join("connect/token").unwrap().as_str(),
            "https://identity.bitwarden.com/connect/token"
        );
        assert_eq!(us.web_vault.as_str(), "https://vault.bitwarden.com/");
        let eu = Environment::from_region(&Region::Eu).unwrap();
        assert_eq!(
            eu.api.join("sync").unwrap().as_str(),
            "https://api.bitwarden.eu/sync"
        );
    }

    #[test]
    fn self_hosted_with_path_and_trailing_slash() {
        for base in ["https://host/vw", "https://host/vw/", "https://host/vw//"] {
            let env = Environment::from_region(&Region::SelfHosted(base.parse().unwrap())).unwrap();
            assert_eq!(
                env.identity.join("connect/token").unwrap().as_str(),
                "https://host/vw/identity/connect/token"
            );
            assert_eq!(
                env.api.join("sync").unwrap().as_str(),
                "https://host/vw/api/sync"
            );
            assert_eq!(env.web_vault.as_str(), "https://host/vw/");
        }
    }

    #[test]
    fn self_hosted_http_non_loopback_is_rejected() {
        assert!(matches!(
            Environment::from_region(&Region::SelfHosted(
                "http://vault.example.com".parse().unwrap()
            )),
            Err(crate::Error::InsecureServerUrl)
        ));
    }

    #[test]
    fn self_hosted_http_loopback_is_allowed() {
        for u in [
            "http://127.0.0.1:8099",
            "http://127.1.2.3:8099",
            "http://localhost:8080",
            "http://[::1]:8000",
        ] {
            assert!(
                Environment::from_region(&Region::SelfHosted(u.parse().unwrap())).is_ok(),
                "{u}"
            );
        }
    }

    #[test]
    fn userinfo_in_url_is_rejected() {
        for u in [
            "https://u:p@vault.example.com",
            "https://u@vault.example.com",
            "http://u:p@127.0.0.1:8099",
        ] {
            assert!(
                matches!(
                    Environment::from_region(&Region::SelfHosted(u.parse().unwrap())),
                    Err(crate::Error::InsecureServerUrl)
                ),
                "{u}"
            );
        }
    }

    #[test]
    fn self_hosted_root() {
        let env =
            Environment::from_region(&Region::SelfHosted("https://host".parse().unwrap())).unwrap();
        assert_eq!(env.api.as_str(), "https://host/api/");
        assert_eq!(env.identity.as_str(), "https://host/identity/");
        assert_eq!(env.web_vault.as_str(), "https://host/");
    }
}
