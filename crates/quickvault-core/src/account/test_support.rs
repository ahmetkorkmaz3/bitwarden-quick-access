//! Test helpers shared by the account and manager tests: a scripted local HTTP server.

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::api::environment::{Environment, Region};
use crate::api::ApiClient;

pub(crate) fn token_json(access: &str, refresh: &str) -> String {
    json!({ "access_token": access, "refresh_token": refresh, "expires_in": 3600,
            "token_type": "Bearer" })
    .to_string()
}

/// A one-shot HTTP server: answers each connection with the next scripted response
/// and returns the request lines and `Authorization` headers it saw.
pub(crate) async fn serve(
    responses: Vec<(&'static str, String)>,
) -> (
    ApiClient,
    Url,
    tokio::task::JoinHandle<Vec<(String, String)>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base: Url = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let handle = tokio::spawn(async move {
        let mut seen = Vec::new();
        for (status, body) in responses {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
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
            let line = text.lines().next().unwrap().to_string();
            let auth = text
                .lines()
                .find_map(|l| {
                    l.to_lowercase()
                        .starts_with("authorization:")
                        .then(|| l[14..].trim().to_string())
                })
                .unwrap_or_default();
            seen.push((line, auth));
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
        seen
    });
    let client =
        ApiClient::new(Environment::from_region(&Region::SelfHosted(base.clone())).unwrap());
    (client, base, handle)
}

pub(crate) const REV: &str = "GET /api/accounts/revision-date HTTP/1.1";
pub(crate) const SYNC: &str = "GET /api/sync?excludeDomains=true HTTP/1.1";
pub(crate) const TOKEN: &str = "POST /identity/connect/token HTTP/1.1";

pub(crate) fn lines(seen: &[(String, String)]) -> Vec<&str> {
    seen.iter().map(|(l, _)| l.as_str()).collect()
}
