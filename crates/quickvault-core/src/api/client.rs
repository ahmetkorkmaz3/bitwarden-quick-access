use std::time::Duration;

use serde_json::Value;

use super::environment::Environment;
use super::identity::TwoFactorChallenge;
use crate::Error;

/// Value of the `Bitwarden-Client-Version` header sent on every request.
///
/// Bitwarden's identity server refuses a login without this header
/// ("No client version header found", `ClientVersionValidator.cs` in bitwarden/server at
/// 1115778c). For accounts with v2 encryption it also requires at least 2026.10.1
/// (`MinimumClientVersionForV2Encryption`, `src/Core/KeyManagement/Constants.cs`).
/// The value matches the official CLI release `cli-v2026.11.2`. Keep it at or above the
/// server minimum when Bitwarden raises it.
///
/// Do NOT add `Bitwarden-Client-Name` next to it: see the comment in `post_token_form`.
pub const CLIENT_VERSION: &str = "2026.11.2";

/// HTTP client for one Bitwarden server. Talks only to the URLs in `env`.
#[derive(Debug, Clone)]
pub struct ApiClient {
    pub(crate) http: reqwest::Client,
    pub(crate) env: Environment,
}

impl ApiClient {
    pub fn new(env: Environment) -> ApiClient {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            "Bitwarden-Client-Version",
            reqwest::header::HeaderValue::from_static(CLIENT_VERSION),
        );
        let http = reqwest::Client::builder()
            .user_agent(concat!("QuickVault/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            // Credential POSTs must never follow a redirect to another host.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client config is valid");
        ApiClient { http, env }
    }

    pub fn environment(&self) -> &Environment {
        &self.env
    }
}

pub(crate) fn net_err(e: reqwest::Error) -> Error {
    Error::Network(e.without_url().to_string())
}

pub(crate) fn url_err(_: url::ParseError) -> Error {
    Error::Network("invalid server URL".to_string())
}

/// The `connect/token` grant a failed response belongs to. The same OAuth error means
/// different things per grant: `invalid_grant` on the password grant is a wrong password,
/// on the SSO code grant a bad code, PKCE verifier or `redirect_uri`, and on the refresh
/// grant an expired refresh token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grant {
    Password,
    ApiKey,
    SsoCode,
    Refresh,
}

/// Maps a failed HTTP response to an `Error`. `grant` is `None` for requests that are not
/// `connect/token` calls. Never puts request secrets in the result.
pub(crate) fn map_error(status: u16, body: &str, grant: Option<Grant>) -> Error {
    if status == 429 {
        return Error::RateLimited;
    }
    let json: Option<Value> = serde_json::from_str(body).ok();
    let message = server_message(json.as_ref(), body);

    if status == 400 {
        if let Some(v) = &json {
            let field = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default();
            if field("error_description")
                .to_lowercase()
                .contains("new device verification required")
            {
                return Error::NewDeviceVerificationRequired;
            }
            if let Some(challenge) = TwoFactorChallenge::from_body(v) {
                if challenge.providers.is_empty() {
                    return Error::Protocol("empty two-factor provider list");
                }
                return Error::TwoFactorRequired(challenge);
            }
            let error = field("error");
            let lower = message.to_lowercase();
            // The wrong-password answer. Bitwarden: `ErrorModel.Message` "Username or
            // password is incorrect. Try again." (bitwarden/server
            // src/Identity/IdentityServer/RequestValidators/BaseRequestValidator.cs,
            // `ValidateGrantSpecificContext`); older servers also send `error_description`
            // `invalid_username_or_password`. Vaultwarden 1.37.5: "Username or password is
            // incorrect. Try again" with an empty `error`.
            let wrong_password = field("error_description") == "invalid_username_or_password"
                || lower.contains("username or password is incorrect");
            match grant {
                // Only a wrong password is `InvalidCredentials`. Bitwarden sends
                // `invalid_grant` for many refusals (SSO required, key migration required,
                // other policies); those stay `Server` so the message reaches the user.
                Some(Grant::Password) => {
                    if wrong_password {
                        return Error::InvalidCredentials;
                    }
                }
                Some(Grant::ApiKey) => {
                    // Bitwarden rejects a wrong client id or secret with `invalid_client`;
                    // Vaultwarden answers "Invalid client_id" or "Incorrect client_secret"
                    // with an empty `error`. `invalid_grant` here is a refusal like above.
                    if error == "invalid_client"
                        || wrong_password
                        || lower.contains("invalid client_id")
                        || lower.contains("invalid client_secret")
                        || lower.contains("incorrect client_secret")
                    {
                        return Error::InvalidCredentials;
                    }
                }
                Some(Grant::SsoCode) | Some(Grant::Refresh) | None => {}
            }
        }
    }

    Error::Server { status, message }
}

/// The human-readable message of an error body: `ErrorModel.Message`, then `message` or
/// `error_description`, then the OAuth `error` code, else the first 200 characters.
fn server_message(json: Option<&Value>, body: &str) -> String {
    if let Some(v) = json {
        let text = |m: &Value, k: &str| {
            m.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        };
        let from_model = ["ErrorModel", "errorModel"]
            .iter()
            .filter_map(|k| v.get(*k))
            .find_map(|m| ["Message", "message"].iter().find_map(|k| text(m, k)));
        let top = ["Message", "message", "error_description", "error"]
            .iter()
            .find_map(|k| text(v, k));
        if let Some(m) = from_model.or(top) {
            return m;
        }
    }
    body.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_two_factor_list_is_protocol_error() {
        let body = r#"{"error":"invalid_grant","TwoFactorProviders2":{}}"#;
        assert!(matches!(
            map_error(400, body, Some(Grant::Password)),
            Error::Protocol(_)
        ));
        // A list whose keys are all non-numeric is just as unusable.
        let body = r#"{"error":"invalid_grant","TwoFactorProviders2":{"x":null}}"#;
        assert!(matches!(
            map_error(400, body, Some(Grant::Password)),
            Error::Protocol(_)
        ));
    }

    #[test]
    fn rate_limit_maps_to_rate_limited() {
        assert!(matches!(map_error(429, "", None), Error::RateLimited));
    }

    #[test]
    fn unknown_error_keeps_message() {
        let e = map_error(500, r#"{"message":"boom"}"#, None);
        assert!(matches!(e, Error::Server { status: 500, ref message } if message == "boom"));
    }

    #[test]
    fn error_model_message_is_used() {
        let e = map_error(400, r#"{"ErrorModel":{"Message":"bad email"}}"#, None);
        assert!(matches!(e, Error::Server { status: 400, ref message } if message == "bad email"));
    }

    #[test]
    fn non_json_body_is_cut_to_200_chars() {
        let body = "x".repeat(500);
        match map_error(502, &body, None) {
            Error::Server { message, .. } => assert_eq!(message.len(), 200),
            other => panic!("unexpected {other:?}"),
        }
    }

    const INVALID_GRANT: &str =
        r#"{"error":"invalid_grant","error_description":"invalid_username_or_password"}"#;

    #[test]
    fn invalid_grant_on_password_and_api_key_is_invalid_credentials() {
        for grant in [Grant::Password, Grant::ApiKey] {
            let e = map_error(400, INVALID_GRANT, Some(grant));
            assert!(matches!(e, Error::InvalidCredentials), "{grant:?}: {e:?}");
        }
    }

    /// bitwarden/server BaseRequestValidator.cs (`ValidateGrantSpecificContext` ->
    /// `BuildErrorResultAsync`): `error` is `invalid_grant`, the text is in `ErrorModel`.
    const BITWARDEN_WRONG_PASSWORD: &str = r#"{"error":"invalid_grant","ErrorModel":{"Message":"Username or password is incorrect. Try again.","Object":"error"}}"#;
    const VAULTWARDEN_WRONG_PASSWORD: &str = r#"{"message":"Username or password is incorrect. Try again","errorModel":{"message":"Username or password is incorrect. Try again","object":"error"},"error":"","error_description":""}"#;
    const MIGRATION_REFUSAL: &str = r#"{"error":"invalid_grant","ErrorModel":{"Message":"Encryption key migration is required. Please log in to the web vault at https://vault.example.test","Object":"error"}}"#;

    #[test]
    fn wrong_password_bodies_are_invalid_credentials() {
        for body in [
            BITWARDEN_WRONG_PASSWORD,
            VAULTWARDEN_WRONG_PASSWORD,
            INVALID_GRANT,
        ] {
            let e = map_error(400, body, Some(Grant::Password));
            assert!(matches!(e, Error::InvalidCredentials), "{body}: {e:?}");
        }
    }

    #[test]
    fn other_password_refusals_are_server_errors_with_message() {
        match map_error(400, MIGRATION_REFUSAL, Some(Grant::Password)) {
            Error::Server {
                status: 400,
                message,
            } => {
                assert!(message.starts_with("Encryption key migration is required"))
            }
            e => panic!("{e:?}"),
        }
        // A bare `invalid_grant` with no wrong-password marker is not a wrong password.
        assert!(matches!(
            map_error(400, r#"{"error":"invalid_grant"}"#, Some(Grant::Password)),
            Error::Server { status: 400, .. }
        ));
        // Same rule for the API-key grant: `invalid_grant` there is a policy refusal.
        assert!(matches!(
            map_error(400, MIGRATION_REFUSAL, Some(Grant::ApiKey)),
            Error::Server { status: 400, .. }
        ));
    }

    #[test]
    fn invalid_grant_on_sso_code_and_refresh_is_server_error() {
        for grant in [Grant::SsoCode, Grant::Refresh] {
            match map_error(400, r#"{"error":"invalid_grant"}"#, Some(grant)) {
                Error::Server {
                    status: 400,
                    message,
                } => {
                    assert_eq!(message, "invalid_grant", "{grant:?}")
                }
                e => panic!("{grant:?}: {e:?}"),
            }
        }
    }

    #[test]
    fn invalid_grant_outside_a_grant_is_server_error() {
        assert!(matches!(
            map_error(400, INVALID_GRANT, None),
            Error::Server { status: 400, .. }
        ));
    }

    #[test]
    fn sso_required_on_password_grant_is_server_error() {
        let body = r#"{"error":"invalid_grant","error_description":"sso_required","ErrorModel":{"Message":"SSO authentication is required."}}"#;
        match map_error(400, body, Some(Grant::Password)) {
            Error::Server {
                status: 400,
                message,
            } => {
                assert_eq!(message, "SSO authentication is required.")
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn api_key_rejections_are_invalid_credentials() {
        let vw = |m: &str| {
            format!(
                r#"{{"message":"{m}","errorModel":{{"message":"{m}","object":"error"}},"error":"","error_description":""}}"#
            )
        };
        for body in [
            r#"{"error":"invalid_client"}"#.to_string(),
            r#"{"error":"invalid_client","error_description":"Invalid client_secret"}"#.to_string(),
            vw("Invalid client_id"),
            vw("Incorrect client_secret"),
        ] {
            let e = map_error(400, &body, Some(Grant::ApiKey));
            assert!(matches!(e, Error::InvalidCredentials), "{body}: {e:?}");
        }
        // The same answer on another grant is not a credentials problem.
        assert!(matches!(
            map_error(400, r#"{"error":"invalid_client"}"#, Some(Grant::Refresh)),
            Error::Server { .. }
        ));
    }

    #[test]
    fn vaultwarden_wrong_password_only_on_password_grant() {
        let body = r#"{"message":"Username or password is incorrect. Try again","errorModel":{"message":"Username or password is incorrect. Try again","object":"error"},"error":"","error_description":""}"#;
        assert!(matches!(
            map_error(400, body, Some(Grant::Password)),
            Error::InvalidCredentials
        ));
        assert!(matches!(
            map_error(400, body, Some(Grant::SsoCode)),
            Error::Server { .. }
        ));
    }

    #[test]
    fn two_factor_and_new_device_apply_to_sso_code_grant() {
        let tf = r#"{"error":"invalid_grant","TwoFactorProviders2":{"0":null}}"#;
        assert!(matches!(
            map_error(400, tf, Some(Grant::SsoCode)),
            Error::TwoFactorRequired(_)
        ));
        let nd =
            r#"{"error":"invalid_grant","error_description":"New device verification required."}"#;
        assert!(matches!(
            map_error(400, nd, Some(Grant::SsoCode)),
            Error::NewDeviceVerificationRequired
        ));
    }

    #[test]
    fn two_factor_body_maps_to_challenge() {
        use crate::api::identity::TwoFactorProvider;
        let body = r#"{"error":"invalid_grant","TwoFactorProviders":["0","1"],"TwoFactorProviders2":{"0":null,"1":{"Email":"a***@b.c"}}}"#;
        match map_error(400, body, Some(Grant::Password)) {
            Error::TwoFactorRequired(c) => {
                assert_eq!(
                    c.providers,
                    vec![TwoFactorProvider::Authenticator, TwoFactorProvider::Email]
                );
                assert_eq!(c.raw["1"]["Email"], "a***@b.c");
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn two_factor_unknown_provider_is_other() {
        use crate::api::identity::TwoFactorProvider;
        let body = r#"{"error":"invalid_grant","TwoFactorProviders2":{"4":null,"7":{}}}"#;
        match map_error(400, body, Some(Grant::Password)) {
            Error::TwoFactorRequired(c) => assert_eq!(
                c.providers,
                vec![TwoFactorProvider::Other(4), TwoFactorProvider::WebAuthn]
            ),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn vaultwarden_wrong_password_maps_to_invalid_credentials() {
        let body = r#"{"message":"Username or password is incorrect. Try again","errorModel":{"message":"Username or password is incorrect. Try again","object":"error"},"error":"","error_description":""}"#;
        assert!(matches!(
            map_error(400, body, Some(Grant::Password)),
            Error::InvalidCredentials
        ));
    }

    #[test]
    fn new_device_body_maps_to_new_device() {
        let body =
            r#"{"error":"invalid_grant","error_description":"New device verification required."}"#;
        assert!(matches!(
            map_error(400, body, Some(Grant::Password)),
            Error::NewDeviceVerificationRequired
        ));
    }

    #[test]
    fn new_device_maps_case_insensitively() {
        let e = map_error(
            400,
            r#"{"error":"invalid_grant","error_description":"New Device Verification Required"}"#,
            Some(Grant::Password),
        );
        assert!(matches!(e, Error::NewDeviceVerificationRequired));
    }
}
