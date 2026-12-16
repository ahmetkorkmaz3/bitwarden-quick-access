use std::time::Duration;

use serde_json::Value;

use super::environment::Environment;
use crate::Error;

/// HTTP client for one Bitwarden server. Talks only to the URLs in `env`.
#[derive(Debug, Clone)]
pub struct ApiClient {
    pub(crate) http: reqwest::Client,
    pub(crate) env: Environment,
}

impl ApiClient {
    pub fn new(env: Environment) -> ApiClient {
        let http = reqwest::Client::builder()
            .user_agent(concat!("QuickVault/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client config is valid");
        ApiClient { http, env }
    }

    pub fn environment(&self) -> &Environment {
        &self.env
    }
}

/// Maps a failed HTTP response to an `Error`. Never puts request secrets in the result.
pub(crate) fn map_error(status: u16, body: &str) -> Error {
    if status == 429 {
        return Error::RateLimited;
    }
    let json: Option<Value> = serde_json::from_str(body).ok();
    let field = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);

    if status == 400 {
        if let Some(v) = &json {
            let description = field(v, "error_description").unwrap_or_default();
            if description
                .to_lowercase()
                .contains("new device verification required")
            {
                return Error::NewDeviceVerificationRequired;
            }
            // Task 4: insert the `TwoFactorProviders2` -> `TwoFactorRequired(..)` row here,
            // before the plain invalid_grant row below.
            if field(v, "error").as_deref() == Some("invalid_grant") {
                return Error::InvalidCredentials;
            }
        }
    }

    Error::Server {
        status,
        message: server_message(json.as_ref(), body),
    }
}

fn server_message(json: Option<&Value>, body: &str) -> String {
    if let Some(v) = json {
        let from_model = ["ErrorModel", "errorModel"]
            .iter()
            .filter_map(|k| v.get(*k))
            .find_map(|m| {
                ["Message", "message"]
                    .iter()
                    .find_map(|k| m.get(*k).and_then(Value::as_str))
            });
        let top = ["Message", "message", "error_description"]
            .iter()
            .find_map(|k| v.get(*k).and_then(Value::as_str));
        if let Some(m) = from_model.or(top) {
            return m.to_owned();
        }
    }
    body.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_maps_to_rate_limited() {
        assert!(matches!(map_error(429, ""), Error::RateLimited));
    }

    #[test]
    fn unknown_error_keeps_message() {
        let e = map_error(500, r#"{"message":"boom"}"#);
        assert!(matches!(e, Error::Server { status: 500, ref message } if message == "boom"));
    }

    #[test]
    fn error_model_message_is_used() {
        let e = map_error(400, r#"{"ErrorModel":{"Message":"bad email"}}"#);
        assert!(matches!(e, Error::Server { status: 400, ref message } if message == "bad email"));
    }

    #[test]
    fn non_json_body_is_cut_to_200_chars() {
        let body = "x".repeat(500);
        match map_error(502, &body) {
            Error::Server { message, .. } => assert_eq!(message.len(), 200),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn invalid_grant_maps_to_invalid_credentials() {
        let e = map_error(
            400,
            r#"{"error":"invalid_grant","error_description":"invalid_username_or_password"}"#,
        );
        assert!(matches!(e, Error::InvalidCredentials));
    }

    #[test]
    fn new_device_maps_case_insensitively() {
        let e = map_error(
            400,
            r#"{"error":"invalid_grant","error_description":"New Device Verification Required"}"#,
        );
        assert!(matches!(e, Error::NewDeviceVerificationRequired));
    }
}
