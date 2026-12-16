//! Bitwarden URI matching (pure functions, no I/O).
//!
//! Reference: bitwarden/clients `libs/common/src/vault/models/view/login-uri.view.ts`
//! (`matchesUri`) and `Utils.getDomain`/`getHost`.
//!
//! Differences from the official client, by design:
//! - Equivalent domains (Bitwarden "global/custom equivalent domains") are NOT supported in this plan.
//! - Host compares host and port with the scheme default applied (`:443` equals no port).
//! - Non-http(s) item URIs (`androidapp://`) never match a web page under Domain.

use regex::{Regex, RegexBuilder};
use url::Url;

use super::model::UriMatchType;

/// Does `item_uri` (a login URI from the vault) match the page URL?
///
/// `match_type` is the per-URI setting, `default` the account-wide one.
pub fn uri_matches(
    item_uri: &str,
    match_type: Option<UriMatchType>,
    default: UriMatchType,
    page: &Url,
) -> bool {
    let item_uri = item_uri.trim();
    if item_uri.is_empty() {
        return false;
    }
    let match_type = match_type.unwrap_or(default);
    if match_type == UriMatchType::Never {
        return false;
    }
    // A page URL with userinfo (`https://github.com@evil.com/`) is never trusted, for any
    // match type (a regular expression on the URL text is fooled by it too).
    if has_userinfo(page) {
        return false;
    }
    if match_type == UriMatchType::RegularExpression {
        // Like the official client the pattern runs on the page URL text.
        return regex_matches(item_uri, page.as_str());
    }

    // An item URI without a scheme ("github.com") is read as https.
    let prefixed;
    let raw = if item_uri.contains("://") {
        item_uri
    } else {
        prefixed = format!("https://{item_uri}");
        prefixed.as_str()
    };
    let item = Url::parse(raw).ok();

    match match_type {
        UriMatchType::Domain => {
            let Some(item) = item.as_ref() else {
                return false;
            };
            if !is_web(item) || !is_web(page) {
                return false;
            }
            match (
                item.host_str().and_then(base_domain),
                page.host_str().and_then(base_domain),
            ) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            }
        }
        UriMatchType::Host => item.as_ref().is_some_and(|i| same_origin_host(i, page)),
        // Security over parity with the official client: a raw string prefix is not
        // enough (`https://github.com` is a prefix of `https://github.com.evil.com/`).
        // Scheme, host and effective port must be equal too, and the normalized page
        // URL must start with the normalized item URL.
        UriMatchType::StartsWith => item.as_ref().is_some_and(|i| {
            i.scheme() == page.scheme()
                && same_origin_host(i, page)
                && page.as_str().starts_with(i.as_str())
        }),
        UriMatchType::Exact => {
            let p = page.as_str();
            p == raw || item.as_ref().is_some_and(|i| p == i.as_str())
        }
        UriMatchType::RegularExpression | UriMatchType::Never => false,
    }
}

fn has_userinfo(u: &Url) -> bool {
    !u.username().is_empty() || u.password().is_some()
}

fn norm_host(u: &Url) -> Option<&str> {
    u.host_str()
        .map(|h| h.trim_end_matches('.'))
        .filter(|h| !h.is_empty())
}

/// Host (trailing dot stripped; the url crate already lowercases and punycodes)
/// and effective port are equal.
fn same_origin_host(a: &Url, b: &Url) -> bool {
    norm_host(a).is_some()
        && norm_host(a) == norm_host(b)
        && a.port_or_known_default() == b.port_or_known_default()
}

fn is_web(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
}

/// Registrable domain via the public suffix list. IP addresses and hosts
/// without a known registrable domain (`localhost`) return the host itself,
/// as the official client does.
pub fn base_domain(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    if host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
        return Some(host);
    }
    match psl::domain_str(&host) {
        Some(d) => Some(d.to_string()),
        None => Some(host),
    }
}

const REGEX_SIZE_LIMIT: usize = 1 << 20;
const REGEX_CACHE_MAX: usize = 64;

thread_local! {
    // Compiled patterns, `None` for invalid ones. Cleared when full.
    static REGEX_CACHE: std::cell::RefCell<std::collections::HashMap<String, Option<Regex>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn regex_matches(pattern: &str, text: &str) -> bool {
    REGEX_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains_key(pattern) {
            if c.len() >= REGEX_CACHE_MAX {
                // Evict one entry, keep the rest warm.
                if let Some(k) = c.keys().next().cloned() {
                    c.remove(&k);
                }
            }
            let re = RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(REGEX_SIZE_LIMIT)
                .build()
                .ok();
            c.insert(pattern.to_string(), re);
        }
        c.get(pattern)
            .and_then(|r| r.as_ref())
            .is_some_and(|r| r.is_match(text))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use UriMatchType::*;

    fn m(item: &str, t: UriMatchType, page: &str) -> bool {
        uri_matches(item, Some(t), Domain, &Url::parse(page).unwrap())
    }

    #[test]
    fn table() {
        let cases: &[(&str, UriMatchType, &str, bool)] = &[
            (
                "https://github.com/login",
                Domain,
                "https://gist.github.com/x",
                true,
            ),
            (
                "https://example.co.uk",
                Domain,
                "https://login.example.co.uk",
                true,
            ),
            (
                "https://example.co.uk",
                Domain,
                "https://other.co.uk",
                false,
            ),
            (
                "https://a.example.com:8443",
                Host,
                "https://a.example.com/",
                false,
            ),
            (
                "https://a.example.com:443",
                Host,
                "https://a.example.com/",
                true,
            ),
            (
                "https://site.com/app",
                StartsWith,
                "https://site.com/app/x",
                true,
            ),
            (
                "https://site.com/app",
                Exact,
                "https://site.com/app/",
                false,
            ),
            ("https://site.com/app", Exact, "https://site.com/app", true),
            (
                r"^https://.*\.corp\.com/",
                RegularExpression,
                "https://x.corp.com/",
                true,
            ),
            ("(", RegularExpression, "https://x.com", false),
            ("github.com", Domain, "https://github.com", true),
            ("androidapp://com.x", Domain, "https://x.com", false),
            (
                "https://192.168.1.10:8000",
                Domain,
                "https://192.168.1.10:9000",
                true,
            ),
            (
                "https://192.168.1.10",
                Domain,
                "https://192.168.1.11",
                false,
            ),
            (
                "http://localhost:3000",
                Domain,
                "http://localhost:4000",
                true,
            ),
            ("https://github.com", Never, "https://github.com", false),
            (
                "https://GitHub.com",
                Domain,
                "https://gist.github.com",
                true,
            ),
            ("", Domain, "https://github.com", false),
        ];
        for (item, t, page, want) in cases {
            assert_eq!(m(item, *t, page), *want, "{item} {t:?} {page}");
        }
    }

    #[test]
    fn default_and_override() {
        let p = Url::parse("https://github.com/").unwrap();
        assert!(uri_matches("https://github.com", None, Domain, &p));
        assert!(!uri_matches("https://github.com", None, Never, &p));
        assert!(!uri_matches("https://github.com", Some(Never), Domain, &p));
    }

    #[test]
    fn page_non_web_scheme_no_domain_match() {
        let p = Url::parse("androidapp://com.x").unwrap();
        assert!(!uri_matches("androidapp://com.x", Some(Domain), Domain, &p));
    }

    #[test]
    fn huge_regex_does_not_panic() {
        assert!(!m("(a{1000}){1000}", RegularExpression, "https://x.com"));
    }

    #[test]
    fn startswith_is_not_fooled_by_string_prefix() {
        for page in [
            "https://github.com.evil.com/",
            "https://github.com@evil.com/",
        ] {
            assert!(!m("https://github.com", StartsWith, page), "{page}");
        }
        assert!(m(
            "https://github.com",
            StartsWith,
            "https://github.com/login"
        ));
        assert!(m(
            "https://GitHub.com/a",
            StartsWith,
            "https://github.com/a/b"
        ));
        assert!(!m("https://github.com", StartsWith, "http://github.com/"));
        assert!(!m(
            "https://github.com",
            StartsWith,
            "https://github.com:8443/"
        ));
    }

    #[test]
    fn userinfo_page_never_matches() {
        let p = "https://user:pw@github.com/";
        for t in [Domain, Host, StartsWith, Exact] {
            assert!(!m("https://github.com/", t, p), "{t:?}");
        }
        assert!(!m(
            "https://github.com",
            Domain,
            "https://github.com@evil.com/"
        ));
        for page in [p, "https://github.com@evil.com/", "https://u@github.com/"] {
            for pattern in [r"^https://github\.com", r"github\.com", ".*"] {
                assert!(!m(pattern, RegularExpression, page), "{pattern} {page}");
            }
        }
    }

    #[test]
    fn host_edge_cases() {
        assert!(m("https://a.com.", Host, "https://a.com/"));
        assert!(m("https://a.com", Host, "https://a.com./"));
        assert!(m("https://a.com", Host, "https://A.COM/"));
        assert!(!m("https://co.uk", Domain, "https://x.co.uk"));
        assert!(m("https://bücher.de", Domain, "https://xn--bcher-kva.de/"));
        assert!(m(
            "https://xn--bcher-kva.de",
            Domain,
            "https://www.bücher.de/"
        ));
        assert!(m("https://example.com", Domain, "https://WWW.Example.COM/"));
    }

    #[test]
    fn regex_case_insensitive_and_cache_eviction() {
        assert!(m("^HTTPS://X\\.COM/", RegularExpression, "https://x.com/"));
        for i in 0..(REGEX_CACHE_MAX + 20) {
            assert!(m(
                &format!("x{i}\\.com"),
                RegularExpression,
                &format!("https://x{i}.com/")
            ));
        }
        REGEX_CACHE.with(|c| assert!(c.borrow().len() <= REGEX_CACHE_MAX));
        assert!(m("x0\\.com", RegularExpression, "https://x0.com/"));
    }

    #[test]
    fn base_domain_cases() {
        assert_eq!(
            base_domain("a.b.example.co.uk").as_deref(),
            Some("example.co.uk")
        );
        assert_eq!(base_domain("10.0.0.1").as_deref(), Some("10.0.0.1"));
        assert_eq!(base_domain("localhost").as_deref(), Some("localhost"));
        assert_eq!(base_domain("[::1]").as_deref(), Some("[::1]"));
    }
}
