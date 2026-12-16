//! SSO login through the web vault with a local callback listener.
//!
//! The flow mirrors the official CLI (bitwarden/clients, apps/cli/src/auth/commands/
//! login.command.ts at commit 94cf7434ab1b0c14160f1310b894f8f3f51ff77a): PKCE, a random
//! state, a listener on the first free port of 8065-8070, and the web vault URL
//! `{web_vault}#/sso?clientId=..&redirectUri=http://localhost:<port>&...`. The server
//! accepts exactly these redirect URIs for the `cli` and `desktop` clients
//! (bitwarden/server src/Identity/IdentityServer/StaticClientStore.cs, `LocalhostPortUris`).

use std::ops::RangeInclusive;
use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::Rng;
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use url::Url;
use zeroize::Zeroizing;

use super::Environment;
use crate::device::ClientId;
use crate::{Error, Result};

/// The ports the server accepts in `http://localhost:<port>` redirect URIs.
pub const SSO_PORTS: RangeInclusive<u16> = 8065..=8070;

/// The web vault appends `_identifier=<org>` to the state it hands to the identity server
/// (bitwarden/clients libs/auth/src/angular/sso/sso.component.ts, `buildAuthorizeUrl`).
const IDENTIFIER_MARK: &str = "_identifier=";

/// Longest request head the listener reads.
const MAX_REQUEST_HEAD: usize = 8 * 1024;
/// How long one connection may take to send its request head.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

const SUCCESS_PAGE: &str = "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
<title>QuickVault</title></head><body>\
<p>QuickVault: giriş tamamlandı, bu sekmeyi kapatabilirsiniz.</p></body></html>";
const FAILURE_PAGE: &str = "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
<title>QuickVault</title></head><body>\
<p>QuickVault: giriş tamamlanamadı. Terminale dönün.</p></body></html>";

/// PKCE pair. The verifier is 64 random bytes in base64url (86 characters).
pub struct Pkce {
    pub verifier: Zeroizing<String>,
    pub challenge: String,
}

impl Pkce {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Pkce {
        let mut bytes = Zeroizing::new([0u8; 64]);
        rand::rng().fill_bytes(&mut *bytes);
        let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(*bytes));
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Pkce {
            verifier,
            challenge,
        }
    }
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pkce(..)")
    }
}

/// A random SSO state: 32 bytes (256 bits) in base64url.
pub fn new_state() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Percent-encodes like JavaScript `encodeURIComponent`.
fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The web vault page that starts SSO. Same format as the official clients
/// (bitwarden/clients libs/common/src/auth/sso-login/sso-url.service.ts): `email` and
/// `identifier` are left out when empty.
pub fn sso_url(
    env: &Environment,
    client: ClientId,
    redirect_port: u16,
    state: &str,
    challenge: &str,
    email: &str,
    org_identifier: &str,
) -> Url {
    let mut s = format!(
        "{}#/sso?clientId={}&redirectUri={}&state={}&codeChallenge={}",
        env.web_vault,
        client.as_str(),
        encode_component(&redirect_uri(redirect_port)),
        encode_component(state),
        encode_component(challenge),
    );
    if !email.is_empty() {
        s.push_str("&email=");
        s.push_str(&encode_component(email));
    }
    if !org_identifier.is_empty() {
        s.push_str("&identifier=");
        s.push_str(&encode_component(org_identifier));
    }
    Url::parse(&s).expect("web vault URL with an encoded fragment is valid")
}

/// The redirect URI registered for the `cli` and `desktop` clients.
pub fn redirect_uri(port: u16) -> String {
    format!("http://localhost:{port}")
}

/// True when the returned state is ours, with or without the web vault's
/// `_identifier=<org>` suffix. The official CLI compares the part before the suffix
/// (`checkState` in apps/cli/src/auth/commands/login.command.ts).
pub fn state_matches(received: &str, expected: &str) -> bool {
    let base = match received.find(IDENTIFIER_MARK) {
        Some(i) => &received[..i],
        None => received,
    };
    !expected.is_empty() && base == expected
}

/// True when this machine can bind the IPv6 loopback. Port 0 never conflicts, so a
/// failure here means IPv6 is off, not that a port is taken.
pub(crate) fn ipv6_loopback_available() -> bool {
    std::net::TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0)).is_ok()
}

/// Binds one loopback address without `SO_REUSEADDR`. With it (tokio and std set it on
/// Unix), a bind to `127.0.0.1:P` or `[::1]:P` succeeds while another process holds the
/// wildcard `[::]:P` or `0.0.0.0:P`, and that process can then get the callback.
fn bind_exclusive(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let socket = if addr.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    socket.set_reuseaddr(false)?;
    socket.bind(addr)?;
    socket.listen(64)
}

/// A bound callback listener on the loopback addresses. Bind first, build the SSO URL
/// with [`SsoListener::port`], open the browser, then [`SsoListener::wait`].
///
/// The redirect URI names `localhost`, and browsers try `::1` before `127.0.0.1`. So the
/// listener holds the port on both `127.0.0.1` and `[::1]`. It skips `[::1]` only when the
/// machine cannot bind the IPv6 loopback at all.
pub struct SsoListener {
    v4: TcpListener,
    v6: Option<TcpListener>,
    port: u16,
}

impl SsoListener {
    /// Binds the first port of `ports` that is free on `127.0.0.1` and on `[::1]`.
    pub async fn bind(ports: RangeInclusive<u16>) -> Result<SsoListener> {
        let ipv6 = ipv6_loopback_available();
        for port in ports {
            let Ok(v4) = bind_exclusive((Ipv4Addr::LOCALHOST, port).into()) else {
                continue;
            };
            let v6 = if ipv6 {
                match bind_exclusive((Ipv6Addr::LOCALHOST, port).into()) {
                    Ok(l) => Some(l),
                    Err(_) => continue,
                }
            } else {
                None
            };
            return Ok(SsoListener { v4, v6, port });
        }
        Err(Error::Sso("no free callback port"))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Waits for `GET /?code=..&state=..`. Other paths, other methods, requests without
    /// a code and requests with a foreign state get an error page and the wait goes on. Returns `(port, code)`.
    pub async fn wait(self, state: String, timeout: Duration) -> Result<(u16, String)> {
        let port = self.port;
        match tokio::time::timeout(timeout, self.accept_loop(&state)).await {
            Ok(r) => r.map(|code| (port, code)),
            Err(_) => Err(Error::Sso("timeout")),
        }
    }

    /// Each connection reads its request head in its own task, so an idle connection
    /// (browsers open spare ones) cannot hold up the callback.
    async fn accept_loop(self, state: &str) -> Result<String> {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<(String, TcpStream)>(8);
        loop {
            tokio::select! {
                accepted = accept_any(&self.v4, self.v6.as_ref()) => {
                    let Ok((mut sock, _)) = accepted else { continue };
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if let Ok(Ok(Some(head))) =
                            tokio::time::timeout(READ_TIMEOUT, read_head(&mut sock)).await
                        {
                            let _ = tx.send((head, sock)).await;
                        }
                    });
                }
                Some((head, mut sock)) = rx.recv() => match judge(&head, state) {
                    Verdict::Code(code) => {
                        respond(&mut sock, "200 OK", SUCCESS_PAGE).await;
                        return Ok(code.to_string());
                    }
                    Verdict::Fail(reason) => {
                        respond(&mut sock, "400 Bad Request", FAILURE_PAGE).await;
                        return Err(Error::Sso(reason));
                    }
                    Verdict::Ignore(status) => respond(&mut sock, status, FAILURE_PAGE).await,
                },
            }
        }
    }
}

async fn accept_any(
    v4: &TcpListener,
    v6: Option<&TcpListener>,
) -> std::io::Result<(TcpStream, SocketAddr)> {
    match v6 {
        Some(v6) => tokio::select! {
            r = v4.accept() => r,
            r = v6.accept() => r,
        },
        None => v4.accept().await,
    }
}

/// Binds the first free port of `ports` and waits for the callback.
pub async fn listen_for_code(
    ports: RangeInclusive<u16>,
    state: &str,
    timeout: Duration,
) -> Result<(u16, String)> {
    SsoListener::bind(ports)
        .await?
        .wait(state.to_string(), timeout)
        .await
}

enum Verdict {
    Code(Zeroizing<String>),
    Fail(&'static str),
    Ignore(&'static str),
}

fn judge(head: &str, state: &str) -> Verdict {
    let mut parts = head.lines().next().unwrap_or("").split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" {
        return Verdict::Ignore("405 Method Not Allowed");
    }
    let Ok(url) = Url::parse("http://localhost").and_then(|b| b.join(target)) else {
        return Verdict::Ignore("400 Bad Request");
    };
    if url.path() != "/" {
        return Verdict::Ignore("404 Not Found");
    }
    let mut code = None;
    let mut got_state = None;
    let mut error = false;
    for (k, v) in url.query_pairs() {
        match &*k {
            "code" => code = Some(Zeroizing::new(v.into_owned())),
            "state" => got_state = Some(v.into_owned()),
            "error" => error = true,
            _ => {}
        }
    }
    match (code, got_state, error) {
        // A foreign state is answered and ignored: the wait goes on (stray or forged
        // requests must not end the login).
        (_, Some(s), _) if !state_matches(&s, state) => Verdict::Ignore("400 Bad Request"),
        (_, Some(_), true) => Verdict::Fail("authorization failed"),
        (Some(c), Some(_), false) if !c.is_empty() => Verdict::Code(c),
        _ => Verdict::Ignore("400 Bad Request"),
    }
}

/// Reads up to the end of the request head. `None` when the peer closes first.
async fn read_head(sock: &mut TcpStream) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = sock.read(&mut chunk).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok(Some(String::from_utf8_lossy(&buf[..end]).into_owned()));
        }
        if buf.len() > MAX_REQUEST_HEAD {
            return Ok(None);
        }
    }
}

async fn respond(sock: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Environment, Region};
    use crate::device::ClientId;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use rand::Rng;
    use sha2::{Digest, Sha256};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Listener tests bind real ports: run them one at a time.
    static PORTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// True when `port` binds on 127.0.0.1 and, if IPv6 works, on [::1], without
    /// SO_REUSEADDR.
    fn port_free(port: u16) -> bool {
        let try_bind = |addr: std::net::SocketAddr| {
            let s = if addr.is_ipv4() {
                tokio::net::TcpSocket::new_v4()
            } else {
                tokio::net::TcpSocket::new_v6()
            };
            s.and_then(|s| {
                s.set_reuseaddr(false)?;
                s.bind(addr)
            })
            .is_ok()
        };
        try_bind(([127, 0, 0, 1], port).into())
            && (!ipv6_loopback_available()
                || try_bind((std::net::Ipv6Addr::LOCALHOST, port).into()))
    }

    /// A range of `n` free high ports. Tests never touch 8065-8070: another service
    /// (Mattermost, a running qv-probe) may use them.
    fn free_range(n: u16) -> RangeInclusive<u16> {
        let mut base: u16 = 40000 + (rand::rng().next_u32() % 20000) as u16;
        loop {
            if (base..base + n).all(port_free) {
                return base..=base + n - 1;
            }
            base = if base > 60000 { 40000 } else { base + n };
        }
    }

    async fn send_to(addr: std::net::SocketAddr, request: &str) -> String {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }

    async fn send(port: u16, request: &str) -> String {
        send_to(([127, 0, 0, 1], port).into(), request).await
    }

    fn get(path: &str) -> String {
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n")
    }

    #[test]
    fn pkce_challenge_is_sha256_of_verifier() {
        let p = Pkce::new();
        let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(p.verifier.as_bytes()));
        assert_eq!(p.challenge, expected);
        // 64 random bytes in base64url without padding.
        assert_eq!(p.verifier.len(), 86);
        assert_eq!(
            URL_SAFE_NO_PAD.decode(p.verifier.as_bytes()).unwrap().len(),
            64
        );
        assert_ne!(Pkce::new().verifier, p.verifier);
    }

    #[test]
    fn state_is_random_base64url() {
        let a = new_state();
        let b = new_state();
        assert_ne!(a, b);
        assert!(URL_SAFE_NO_PAD.decode(a.as_bytes()).unwrap().len() >= 16);
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn sso_url_matches_web_vault_format() {
        let env = Environment::from_region(&Region::Us).unwrap();
        let url = sso_url(
            &env,
            ClientId::Cli,
            8066,
            "st-1",
            "ch_2",
            "a+b@x.test",
            "My Org",
        );
        assert_eq!(
            url.as_str(),
            "https://vault.bitwarden.com/#/sso?clientId=cli\
             &redirectUri=http%3A%2F%2Flocalhost%3A8066&state=st-1&codeChallenge=ch_2\
             &email=a%2Bb%40x.test&identifier=My%20Org"
        );
        let env = Environment::from_region(&Region::SelfHosted("https://host/vw".parse().unwrap()))
            .unwrap();
        let url = sso_url(&env, ClientId::Desktop, 8065, "s", "c", "", "org");
        assert_eq!(
            url.as_str(),
            "https://host/vw/#/sso?clientId=desktop\
             &redirectUri=http%3A%2F%2Flocalhost%3A8065&state=s&codeChallenge=c&identifier=org"
        );
    }

    /// The brief's listener test. A bad state gets 400 and the wait goes on (R19).
    #[tokio::test]
    async fn listener_returns_code_and_rejects_bad_state() {
        let _guard = PORTS.lock().await;
        let range = free_range(1);
        let port = *range.start();
        let task = tokio::spawn(listen_for_code(range, "s1", Duration::from_secs(5)));
        // Wait for the bind. The empty probe connection must not end the wait.
        while tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let resp = send(port, &get("/?code=abc&state=wrong")).await;
        assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
        assert!(!task.is_finished());
        let resp = send(port, &get("/?code=abc&state=s1")).await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(resp.contains("QuickVault: giriş tamamlandı, bu sekmeyi kapatabilirsiniz."));
        assert!(resp.contains("charset=utf-8"));
        assert_eq!(task.await.unwrap().unwrap(), (port, "abc".to_string()));
    }

    #[tokio::test]
    async fn listener_skips_busy_port() {
        let _guard = PORTS.lock().await;
        let range = free_range(3);
        let start = *range.start();
        let first = SsoListener::bind(range.clone()).await.unwrap();
        assert_eq!(first.port(), start);
        let second = SsoListener::bind(range.clone()).await.unwrap();
        assert_eq!(second.port(), start + 1);
        let third = SsoListener::bind(range.clone()).await.unwrap();
        assert_eq!(third.port(), start + 2);
        assert!(matches!(SsoListener::bind(range).await, Err(Error::Sso(_))));
    }

    /// Another process on `[::1]:P` would get the browser's `localhost` callback.
    #[tokio::test]
    async fn listener_skips_port_held_on_ipv6_loopback() {
        if !ipv6_loopback_available() {
            return;
        }
        let _guard = PORTS.lock().await;
        let range = free_range(2);
        let start = *range.start();
        // std sets SO_REUSEADDR, like most servers.
        let _other = std::net::TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, start)).unwrap();
        let l = SsoListener::bind(range).await.unwrap();
        assert_eq!(l.port(), start + 1);
    }

    /// A dual-stack server on `[::]:P` (Mattermost's default on 8065).
    #[tokio::test]
    async fn listener_skips_port_held_on_ipv6_wildcard() {
        if !ipv6_loopback_available() {
            return;
        }
        let _guard = PORTS.lock().await;
        let range = free_range(2);
        let start = *range.start();
        let _other = std::net::TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, start)).unwrap();
        let l = SsoListener::bind(range).await.unwrap();
        assert_eq!(l.port(), start + 1);
    }

    /// The same for a server on `0.0.0.0:P`.
    #[tokio::test]
    async fn listener_skips_port_held_on_ipv4_wildcard() {
        let _guard = PORTS.lock().await;
        let range = free_range(2);
        let start = *range.start();
        let _other = std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, start)).unwrap();
        let l = SsoListener::bind(range).await.unwrap();
        assert_eq!(l.port(), start + 1);
    }

    #[tokio::test]
    async fn listener_accepts_on_ipv6_loopback() {
        if !ipv6_loopback_available() {
            return;
        }
        let _guard = PORTS.lock().await;
        let listener = SsoListener::bind(free_range(1)).await.unwrap();
        let port = listener.port();
        let task = tokio::spawn(listener.wait("s1".to_string(), Duration::from_secs(5)));
        let r = send_to(
            (std::net::Ipv6Addr::LOCALHOST, port).into(),
            &get("/?code=v6&state=s1"),
        )
        .await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert_eq!(task.await.unwrap().unwrap(), (port, "v6".to_string()));
    }

    #[tokio::test]
    async fn listener_ignores_other_paths_and_methods() {
        let _guard = PORTS.lock().await;
        let listener = SsoListener::bind(free_range(1)).await.unwrap();
        let port = listener.port();
        let task = tokio::spawn(listener.wait("s1".to_string(), Duration::from_secs(5)));
        let r = send(port, &get("/favicon.ico")).await;
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");
        let r = send(
            port,
            "POST /?code=x&state=s1 HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert!(r.starts_with("HTTP/1.1 405"), "{r}");
        let r = send(port, &get("/")).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");
        let r = send(port, &get("/?error=access_denied&state=other")).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");
        assert!(!task.is_finished());
        // The web vault appends `_identifier=<org>` to the state (bitwarden/clients
        // sso.component.ts); the official CLI compares the part before it.
        let r = send(port, &get("/?code=c%2B1&state=s1_identifier%3DMyOrg")).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(!r.contains("http://") && !r.contains("https://"));
        assert_eq!(task.await.unwrap().unwrap(), (port, "c+1".to_string()));
    }

    #[tokio::test]
    async fn listener_reports_idp_error_and_timeout() {
        let _guard = PORTS.lock().await;
        let listener = SsoListener::bind(free_range(1)).await.unwrap();
        let port = listener.port();
        let task = tokio::spawn(listener.wait("s1".to_string(), Duration::from_secs(5)));
        let r = send(port, &get("/?error=access_denied&state=s1")).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");
        assert!(matches!(task.await.unwrap(), Err(Error::Sso(_))));

        let listener = SsoListener::bind(free_range(1)).await.unwrap();
        let port = listener.port();
        let task = tokio::spawn(listener.wait("s1".to_string(), Duration::from_millis(300)));
        // A bad state does not end the wait: the timeout does.
        let r = send(port, &get("/?code=x&state=wrong")).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");
        match task.await.unwrap() {
            Err(Error::Sso(m)) => assert_eq!(m, "timeout"),
            other => panic!("expected timeout, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn idle_connection_does_not_block_callback() {
        // Browsers open spare connections that send nothing.
        let _guard = PORTS.lock().await;
        let listener = SsoListener::bind(free_range(1)).await.unwrap();
        let port = listener.port();
        let task = tokio::spawn(listener.wait("s1".to_string(), Duration::from_secs(10)));
        let _idle = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let started = std::time::Instant::now();
        let r = send(port, &get("/?code=abc&state=s1")).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert_eq!(task.await.unwrap().unwrap(), (port, "abc".to_string()));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn state_matching_follows_official_cli() {
        assert!(state_matches("abc", "abc"));
        assert!(state_matches("abc_identifier=org", "abc"));
        assert!(!state_matches("abd_identifier=org", "abc"));
        assert!(!state_matches("abcd", "abc"));
        assert!(!state_matches("", "abc"));
    }
}
