//! Runs the `qv-probe` binary against a local Vaultwarden. Skips when `QV_VAULTWARDEN_URL` is unset.
#[path = "../../quickvault-core/tests/common/mod.rs"]
mod common;

use assert_cmd::Command;
use predicates::prelude::*;

fn probe(base: &str, device_file: &std::path::Path) -> Command {
    let mut cmd = Command::cargo_bin("qv-probe").unwrap();
    cmd.env("QV_PROBE_STDIN", "1")
        .env("QV_PROBE_DEVICE_FILE", device_file)
        .args(["--server", base]);
    cmd
}

#[test]
fn wrong_password_prints_invalid_credentials() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let dir = tempdir();
    probe(base.as_str(), &dir.path().join("device.json"))
        .args(["login-password", "--email", "x@y.z"])
        .write_stdin("definitely wrong\n")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("error: InvalidCredentials"));
}

#[tokio::test]
async fn password_login_succeeds_and_decrypts() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "probe item",
        None,
    )
    .await;
    let dir = tempdir();
    let device_file = dir.path().join("device.json");
    let (email, password) = (user.email.clone(), user.password.clone());
    let out = tokio::task::spawn_blocking(move || {
        probe(base.as_str(), &device_file)
            .args(["login-password", "--email", &email])
            .write_stdin(format!("{password}\n"))
            .assert()
            .success()
            .stdout(predicate::str::contains("login: ok"))
            .stdout(predicate::str::contains("user key: decrypted"))
            .stdout(predicate::str::contains("ciphers: 1"))
            .stdout(predicate::str::contains("cipher names decrypted: 1/1"))
            .stdout(predicate::str::contains("personal: 1/1"))
            .stdout(predicate::str::contains("org: 0/0"))
            .stdout(predicate::str::contains("ciphers with item key: 0"))
            .stdout(predicate::str::contains("first cipher").not())
            .stdout(predicate::str::contains("skipped ciphers: 0"))
            .stdout(predicate::str::contains("failed orgs: 0"))
            .get_output()
            .clone()
    })
    .await
    .unwrap();
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!all.contains(&user.password));
    assert!(!all.contains(&user.email));
    assert!(!all.contains("probe item"));
    // The device file keeps only `id` and `client_id`.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join("device.json")).unwrap())
            .unwrap();
    assert_eq!(saved.as_object().unwrap().len(), 2);
    assert_eq!(saved["client_id"], "cli");
}

#[tokio::test]
async fn api_key_login_succeeds() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "probe item",
        None,
    )
    .await;
    let kdf = quickvault_core::crypto::Kdf::Pbkdf2 {
        iterations: 600_000,
    };
    let mk = quickvault_core::crypto::derive_master_key(&user.password, &user.email, &kdf).unwrap();
    let (client_id, secret) =
        common::fetch_api_key(&base, &user.access_token, &mk.password_hash(&user.password)).await;
    let dir = tempdir();
    let device_file = dir.path().join("device.json");
    let password = user.password.clone();
    let out = tokio::task::spawn_blocking(move || {
        probe(base.as_str(), &device_file)
            .arg("login-apikey")
            .write_stdin(format!("{client_id}\n{secret}\n{password}\n"))
            .assert()
            .success()
            .stdout(predicate::str::contains("login: ok"))
            .stdout(predicate::str::contains("cipher names decrypted: 1/1"))
            .get_output()
            .clone()
    })
    .await
    .unwrap();
    let all =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(!all.contains(&user.email));
}

#[test]
fn http_non_loopback_server_is_rejected() {
    // No network needed: the server URL is refused before any request.
    let dir = tempdir();
    probe("http://vault.example.com/", &dir.path().join("device.json"))
        .args(["login-password", "--email", "x@y.z"])
        .write_stdin("pw\n")
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .code(1)
        .stdout(predicate::str::diff("error: InsecureServerUrl\n"));
}

#[test]
fn userinfo_in_server_url_is_rejected() {
    let dir = tempdir();
    probe(
        "https://user:secret@vault.example.com/",
        &dir.path().join("device.json"),
    )
    .args(["login-password", "--email", "x@y.z"])
    .write_stdin("pw\n")
    .timeout(std::time::Duration::from_secs(20))
    .assert()
    .code(1)
    .stdout(predicate::str::diff("error: InsecureServerUrl\n"))
    .stderr(predicate::str::contains("secret").not());
}

/// A password-grant refusal that is not a wrong password prints `error: Server(400)` and
/// the server message on stderr. Fake server: prelogin, then the token refusal.
#[test]
fn password_refusal_prints_server_message() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let bodies = [
            r#"{"kdf":0,"kdfIterations":5000}"#,
            r#"{"error":"invalid_grant","ErrorModel":{"Message":"Encryption key migration is required.\u001b[31m","Object":"error"}}"#,
        ];
        let statuses = ["200 OK", "400 Bad Request"];
        for (status, body) in statuses.iter().zip(bodies) {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = sock.read(&mut chunk).unwrap();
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
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).unwrap();
        }
    });
    let dir = tempdir();
    let out = probe(&base, &dir.path().join("device.json"))
        .args(["login-password", "--email", "x@y.z"])
        .write_stdin("pw\n")
        .timeout(std::time::Duration::from_secs(30))
        .output()
        .unwrap();
    server.join().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stdout.trim(), "error: Server(400)", "stderr: {stderr}");
    assert!(
        stderr.contains("server message: Encryption key migration is required.[31m"),
        "stderr: {stderr}"
    );
    assert!(!stderr.contains('\u{1b}'));
}

#[test]
fn bad_server_value_is_rejected() {
    Command::cargo_bin("qv-probe")
        .unwrap()
        .args(["--server", "not a url", "login-apikey"])
        .assert()
        .failure();
}

fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// `login-sso` end to end up to the token request, with a fake browser: a script that
/// reads the state and port from the SSO URL and calls the callback like the identity
/// server would. The server address refuses connections, so the token request fails
/// with `error: Network` after the callback was accepted.
#[test]
fn login_sso_accepts_callback_then_requests_token() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir();
    let browser = dir.path().join("browser.sh");
    std::fs::write(
        &browser,
        r#"#!/bin/sh
d=$(dirname "$0")
printf '%s\n' "$1" > "$d/url.txt"
state=$(printf '%s' "$1" | sed -n 's/.*[?&]state=\([^&]*\).*/\1/p')
port=$(printf '%s' "$1" | sed -n 's/.*redirectUri=http%3A%2F%2Flocalhost%3A\([0-9]*\).*/\1/p')
curl -s "http://127.0.0.1:$port/?code=fake-code&state=${state}_identifier%3DMyOrg" > "$d/page.tmp" && mv "$d/page.tmp" "$d/page.html" &
exit 0
"#,
    )
    .unwrap();
    std::fs::set_permissions(&browser, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = probe("http://127.0.0.1:1", &dir.path().join("device.json"))
        .env("QV_PROBE_BROWSER", &browser)
        .args([
            "login-sso",
            "--org",
            "MyOrg",
            "--email",
            "sso-user@example.test",
        ])
        .timeout(std::time::Duration::from_secs(60))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert_eq!(stdout.trim(), "error: Network", "stderr: {stderr}");
    assert!(stderr.contains("sso: callback received"));
    let url = std::fs::read_to_string(dir.path().join("url.txt")).unwrap();
    assert!(url.starts_with(
        "http://127.0.0.1:1/#/sso?clientId=cli&redirectUri=http%3A%2F%2Flocalhost%3A80"
    ));
    assert!(url.contains("&email=sso-user%40example.test&identifier=MyOrg"));
    let state = url
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    assert!(state.len() >= 43);
    let all = stdout + &stderr;
    assert!(!all.contains(state) && !all.contains("sso-user") && !all.contains("fake-code"));
    let mut page = String::new();
    for _ in 0..50 {
        if let Ok(p) = std::fs::read_to_string(dir.path().join("page.html")) {
            page = p;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(page.contains("QuickVault: giriş tamamlandı, bu sekmeyi kapatabilirsiniz."));
}

/// `login-password --save` into a temp store, then `search` offline from that store.
#[tokio::test]
async fn save_then_search_prints_names_and_timings_without_secrets() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher(
        &base,
        &user.access_token,
        &user.user_key,
        "github probe",
        None,
    )
    .await;
    let dir = tempdir();
    let device_file = dir.path().join("device.json");
    let store = dir.path().join("store");
    let (email, password) = (user.email.clone(), user.password.clone());
    let out = tokio::task::spawn_blocking(move || {
        probe(base.as_str(), &device_file)
            .args(["--store", store.to_str().unwrap()])
            .args(["login-password", "--email", &email, "--save"])
            .write_stdin(format!("{password}\n"))
            .assert()
            .success()
            .stdout(predicate::str::contains("login: ok"))
            .stdout(predicate::str::contains("saved: ok"));
        // `search` needs no server: it reads the saved account only.
        let mut search = Command::cargo_bin("qv-probe").unwrap();
        search
            .env("QV_PROBE_STDIN", "1")
            .args(["--store", store.to_str().unwrap(), "search", "github"])
            .write_stdin(format!("{password}\n"))
            .assert()
            .success()
            .get_output()
            .clone()
    })
    .await
    .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(stdout.contains("github probe  |  "), "{stdout}");
    assert!(stdout.contains("unlock ms: "), "{stdout}");
    assert!(stdout.contains("index items: 1"), "{stdout}");
    assert!(stdout.contains("search us: "), "{stdout}");
    let all = format!("{stdout}{stderr}");
    assert!(!all.contains(&user.password));
    assert!(!all.contains(&user.email));
}

#[test]
fn search_with_empty_store_says_no_saved_accounts() {
    let dir = tempdir();
    Command::cargo_bin("qv-probe")
        .unwrap()
        .env("QV_PROBE_STDIN", "1")
        .args(["--store", dir.path().to_str().unwrap(), "search", "x"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("error: no saved accounts"));
}
