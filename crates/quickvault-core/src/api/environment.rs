use url::Url;

/// Which Bitwarden server the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Region {
    Us,
    Eu,
    SelfHosted(Url),
}

/// Base URLs of one Bitwarden server. All URLs end with `/` so `Url::join` appends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub api: Url,
    pub identity: Url,
    pub web_vault: Url,
}

impl Environment {
    pub fn from_region(r: &Region) -> Environment {
        match r {
            Region::Us => Self::fixed("bitwarden.com"),
            Region::Eu => Self::fixed("bitwarden.eu"),
            Region::SelfHosted(base) => {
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
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_and_eu_urls() {
        let us = Environment::from_region(&Region::Us);
        assert_eq!(
            us.identity.join("connect/token").unwrap().as_str(),
            "https://identity.bitwarden.com/connect/token"
        );
        assert_eq!(us.web_vault.as_str(), "https://vault.bitwarden.com/");
        let eu = Environment::from_region(&Region::Eu);
        assert_eq!(
            eu.api.join("sync").unwrap().as_str(),
            "https://api.bitwarden.eu/sync"
        );
    }

    #[test]
    fn self_hosted_with_path_and_trailing_slash() {
        for base in ["https://host/vw", "https://host/vw/", "https://host/vw//"] {
            let env = Environment::from_region(&Region::SelfHosted(base.parse().unwrap()));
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
    fn self_hosted_root() {
        let env = Environment::from_region(&Region::SelfHosted("https://host".parse().unwrap()));
        assert_eq!(env.api.as_str(), "https://host/api/");
        assert_eq!(env.identity.as_str(), "https://host/identity/");
        assert_eq!(env.web_vault.as_str(), "https://host/");
    }
}
