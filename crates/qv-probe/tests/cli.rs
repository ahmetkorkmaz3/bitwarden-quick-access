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
    probe(base.as_str(), &dir.join("device.json"))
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
    let device_file = dir.join("device.json");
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
            .stdout(predicate::str::contains("first cipher name decrypted: yes"))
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
        serde_json::from_str(&std::fs::read_to_string(dir.join("device.json")).unwrap()).unwrap();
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
    let device_file = dir.join("device.json");
    let password = user.password.clone();
    let out = tokio::task::spawn_blocking(move || {
        probe(base.as_str(), &device_file)
            .arg("login-apikey")
            .write_stdin(format!("{client_id}\n{secret}\n{password}\n"))
            .assert()
            .success()
            .stdout(predicate::str::contains("login: ok"))
            .stdout(predicate::str::contains("first cipher name decrypted: yes"))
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
fn http_non_loopback_server_warns() {
    // No network needed: the warning is printed before any request; the request then fails.
    let dir = tempdir();
    probe("http://192.0.2.1:1", &dir.join("device.json"))
        .args(["login-password", "--email", "x@y.z"])
        .write_stdin("pw\n")
        .timeout(std::time::Duration::from_secs(60))
        .assert()
        .stderr(predicate::str::contains("warning: http"));
}

#[test]
fn bad_server_value_is_rejected() {
    Command::cargo_bin("qv-probe")
        .unwrap()
        .args(["--server", "not a url", "login-apikey"])
        .assert()
        .failure();
}

fn tempdir() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("qv-probe-test-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
