use serde::Deserialize;
use url::Url;

use super::client::{map_error, ApiClient};
use crate::crypto::kdf::Kdf;
use crate::{Error, Result};

// KDF parameter limits.
//
// Minimums (client-side hard floor), verbatim from bitwarden/sdk-internal at commit
// 9b1e9af821e049047232be0950faf9678073a686, crates/bitwarden-crypto/src/keys/kdf.rs:
//   const PBKDF2_MIN_ITERATIONS: u32 = 5000;
//   const ARGON2ID_MIN_MEMORY: u32 = 16 * 1024;   // KiB, i.e. 16 MiB
//   const ARGON2ID_MIN_ITERATIONS: u32 = 2;
//   const ARGON2ID_MIN_PARALLELISM: u32 = 1;
//
// The SDK at that commit defines no maximums. Maximums come from the Bitwarden server,
// bitwarden/server (main, 1115778cd68190375a909d700483ba70c0d7e9bd),
// src/Core/KeyManagement/Kdf/KdfConstants.cs (RangeConstant(min, max, default)):
//   PBKDF2_ITERATIONS = (600_000, 2_000_000, 600_000)
//   ARGON2_ITERATIONS = (2, 10, 6)
//   ARGON2_MEMORY     = (15, 1024, 32)   // MiB
//   ARGON2_PARALLELISM= (1, 16, 4)
// The server minimums are not used: older accounts may legitimately sit below them, and
// the SDK floor is what the official clients accept.
const PBKDF2_MIN_ITERATIONS: u32 = 5000;
const PBKDF2_MAX_ITERATIONS: u32 = 2_000_000;
const ARGON2ID_MIN_MEMORY_MIB: u32 = 16; // SDK: 16 * 1024 KiB
const ARGON2ID_MAX_MEMORY_MIB: u32 = 1024;
const ARGON2ID_MIN_ITERATIONS: u32 = 2;
const ARGON2ID_MAX_ITERATIONS: u32 = 10;
const ARGON2ID_MIN_PARALLELISM: u32 = 1;
const ARGON2ID_MAX_PARALLELISM: u32 = 16;

/// Server answer of `POST accounts/prelogin`. Field names may start upper or lower case.
#[derive(Debug, Deserialize)]
pub struct PreloginResponse {
    #[serde(alias = "Kdf")]
    kdf: u8,
    #[serde(rename = "kdfIterations", alias = "KdfIterations")]
    iterations: Option<u32>,
    #[serde(rename = "kdfMemory", alias = "KdfMemory")]
    memory: Option<u32>,
    #[serde(rename = "kdfParallelism", alias = "KdfParallelism")]
    parallelism: Option<u32>,
}

fn in_range(v: u32, min: u32, max: u32) -> bool {
    (min..=max).contains(&v)
}

impl TryFrom<PreloginResponse> for Kdf {
    type Error = Error;

    fn try_from(r: PreloginResponse) -> Result<Kdf> {
        match r.kdf {
            0 => {
                let iterations = r
                    .iterations
                    .ok_or(Error::Crypto("missing PBKDF2 iterations"))?;
                if !in_range(iterations, PBKDF2_MIN_ITERATIONS, PBKDF2_MAX_ITERATIONS) {
                    return Err(Error::Crypto("PBKDF2 iterations out of range"));
                }
                Ok(Kdf::Pbkdf2 { iterations })
            }
            1 => {
                let iterations = r
                    .iterations
                    .ok_or(Error::Crypto("missing Argon2id iterations"))?;
                let memory_mib = r.memory.ok_or(Error::Crypto("missing Argon2id memory"))?;
                let parallelism = r
                    .parallelism
                    .ok_or(Error::Crypto("missing Argon2id parallelism"))?;
                if !in_range(iterations, ARGON2ID_MIN_ITERATIONS, ARGON2ID_MAX_ITERATIONS)
                    || !in_range(memory_mib, ARGON2ID_MIN_MEMORY_MIB, ARGON2ID_MAX_MEMORY_MIB)
                    || !in_range(
                        parallelism,
                        ARGON2ID_MIN_PARALLELISM,
                        ARGON2ID_MAX_PARALLELISM,
                    )
                {
                    return Err(Error::Crypto("Argon2id parameters out of range"));
                }
                Ok(Kdf::Argon2id {
                    iterations,
                    memory_mib,
                    parallelism,
                })
            }
            _ => Err(Error::Crypto("unknown KDF type")),
        }
    }
}

impl ApiClient {
    /// Fetches the account KDF settings. Tries the identity server first and falls back
    /// to the API server on 404 (older Vaultwarden).
    pub async fn prelogin(&self, email: &str) -> Result<Kdf> {
        let body = serde_json::json!({ "email": email });
        let primary = self
            .env
            .identity
            .join("accounts/prelogin")
            .map_err(url_err)?;
        let fallback = self.env.api.join("accounts/prelogin").map_err(url_err)?;
        let mut resp = self.post_json(primary, &body).await?;
        if resp.status().as_u16() == 404 {
            resp = self.post_json(fallback, &body).await?;
        }
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(net_err)?;
        if !(200..300).contains(&status) {
            return Err(map_error(status, &text));
        }
        let parsed: PreloginResponse =
            serde_json::from_str(&text).map_err(|_| Error::Crypto("invalid prelogin response"))?;
        Kdf::try_from(parsed)
    }

    async fn post_json(&self, url: Url, body: &serde_json::Value) -> Result<reqwest::Response> {
        self.http.post(url).json(body).send().await.map_err(net_err)
    }
}

fn net_err(e: reqwest::Error) -> Error {
    Error::Network(e.without_url().to_string())
}

fn url_err(_: url::ParseError) -> Error {
    Error::Network("invalid server URL".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ApiClient, Environment, Region};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn parse(json: &str) -> Result<Kdf> {
        Kdf::try_from(serde_json::from_str::<PreloginResponse>(json).unwrap())
    }

    #[test]
    fn prelogin_parses_both_casings() {
        let a: PreloginResponse = serde_json::from_str(
            r#"{"kdf":1,"kdfIterations":3,"kdfMemory":64,"kdfParallelism":4}"#,
        )
        .unwrap();
        let b: PreloginResponse =
            serde_json::from_str(r#"{"Kdf":0,"KdfIterations":600000}"#).unwrap();
        assert_eq!(
            Kdf::try_from(a).unwrap(),
            Kdf::Argon2id {
                iterations: 3,
                memory_mib: 64,
                parallelism: 4
            }
        );
        assert_eq!(
            Kdf::try_from(b).unwrap(),
            Kdf::Pbkdf2 { iterations: 600000 }
        );
    }

    #[test]
    fn pbkdf2_limits() {
        assert!(parse(r#"{"kdf":0,"kdfIterations":5000}"#).is_ok());
        assert!(parse(r#"{"kdf":0,"kdfIterations":2000000}"#).is_ok());
        assert!(matches!(
            parse(r#"{"kdf":0,"kdfIterations":4999}"#),
            Err(Error::Crypto(_))
        ));
        assert!(matches!(
            parse(r#"{"kdf":0,"kdfIterations":2000001}"#),
            Err(Error::Crypto(_))
        ));
    }

    #[test]
    fn argon2_limits() {
        let ok = |i, m, p| {
            parse(&format!(
                r#"{{"kdf":1,"kdfIterations":{i},"kdfMemory":{m},"kdfParallelism":{p}}}"#
            ))
        };
        assert!(ok(3, 64, 4).is_ok());
        assert!(ok(2, 16, 1).is_ok());
        assert!(ok(10, 1024, 16).is_ok());
        // below minimum
        assert!(matches!(ok(1, 64, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 15, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 64, 0), Err(Error::Crypto(_))));
        // above maximum
        assert!(matches!(ok(11, 64, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 1025, 4), Err(Error::Crypto(_))));
        assert!(matches!(ok(3, 64, 17), Err(Error::Crypto(_))));
    }

    #[test]
    fn argon2_missing_params_and_unknown_kind_rejected() {
        assert!(matches!(
            parse(r#"{"kdf":1,"kdfIterations":3}"#),
            Err(Error::Crypto(_))
        ));
        assert!(matches!(parse(r#"{"kdf":0}"#), Err(Error::Crypto(_))));
        assert!(matches!(
            parse(r#"{"kdf":7,"kdfIterations":600000}"#),
            Err(Error::Crypto(_))
        ));
    }

    async fn serve(
        responses: Vec<(&'static str, String)>,
    ) -> (Url, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let handle = tokio::spawn(async move {
            let mut paths = Vec::new();
            for (status, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    let n = sock.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if buf.len() >= h + 4 + len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&buf).to_string();
                paths.push(text.lines().next().unwrap().to_string());
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            paths
        });
        (base, handle)
    }

    #[tokio::test]
    async fn prelogin_falls_back_to_api_on_404() {
        let (base, handle) = serve(vec![
            ("404 Not Found", String::new()),
            ("200 OK", r#"{"kdf":0,"kdfIterations":600000}"#.to_string()),
        ])
        .await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)));
        let kdf = client.prelogin("a@b.c").await.unwrap();
        assert_eq!(kdf, Kdf::Pbkdf2 { iterations: 600000 });
        let paths = handle.await.unwrap();
        assert!(paths[0].starts_with("POST /identity/accounts/prelogin "));
        assert!(paths[1].starts_with("POST /api/accounts/prelogin "));
    }

    #[tokio::test]
    async fn prelogin_maps_server_errors() {
        let (base, _h) = serve(vec![("429 Too Many Requests", String::new())]).await;
        let client = ApiClient::new(Environment::from_region(&Region::SelfHosted(base)));
        assert!(matches!(
            client.prelogin("a@b.c").await,
            Err(Error::RateLimited)
        ));
    }
}
