//! Compile-time checks: the async API can run on a multi-threaded runtime (its futures are
//! `Send`) and the account types can move between threads. Nothing here runs a future.

use quickvault_core::account::{Account, AccountManager, LoginDone, LoginFlow, SyncDone, SyncJob};
use quickvault_core::api::identity::TokenResponse;
use quickvault_core::api::identity::TwoFactorProvider;
use quickvault_core::api::{ApiClient, Region};
use quickvault_core::crypto::{Kdf, MasterKey};
use quickvault_core::device::DeviceIdentity;
use quickvault_core::store::AccountStore;
use zeroize::Zeroizing;

fn assert_send<T: Send>(_: &T) {}
fn assert_send_sync<T: Send + Sync>() {}

/// Never called: it only has to compile.
#[allow(dead_code, clippy::too_many_arguments)]
fn futures_are_send(
    account: &mut Account,
    store: &AccountStore,
    client: &ApiClient,
    device: &DeviceIdentity,
    master_key: &MasterKey,
    token: TokenResponse,
    token2: TokenResponse,
    job: SyncJob,
) {
    assert_send(&client.refresh("rt", device));
    assert_send(&client.sync("at"));
    assert_send(&client.login_password("a@b.c", "hash", device, None));
    assert_send(&client.login_api_key("user.x", "secret", device));
    assert_send(&client.login_sso_code("code", "verifier", 8065, device));
    assert_send(&client.prelogin("a@b.c"));
    assert_send(&Account::create_from_login(
        store,
        client,
        Region::Us,
        device,
        "a@b.c",
        Kdf::Pbkdf2 { iterations: 1 },
        master_key,
        token,
    ));
    assert_send(&account.unlock_with_password(store, Zeroizing::new(String::new())));
    assert_send(&account.resume_session(
        store,
        "a@b.c",
        Zeroizing::new(String::new()),
        Kdf::Pbkdf2 { iterations: 1 },
        token2,
    ));
    assert_send(&job.run(client));
    assert_send(&account.verify_master_password(Zeroizing::new(String::new())));
}

/// Never called: the login flow's futures are `Send` (the app runs them on a runtime).
#[allow(dead_code)]
fn login_futures_are_send(flow: &mut LoginFlow, store: &AccountStore, flow2: LoginFlow) {
    let z = || Zeroizing::new(String::new());
    assert_send(&flow.start_password("a@b.c", z()));
    assert_send(&flow.start_api_key("user.x", z()));
    assert_send(&flow.start_sso("org", None));
    assert_send(&flow.wait_sso());
    assert_send(&flow.submit_two_factor(TwoFactorProvider::Authenticator, z()));
    assert_send(&flow.send_email_code());
    assert_send(&flow.submit_new_device_code(z()));
    assert_send(&flow.submit_master_password(z()));
    assert_send(&flow2.finish(store));
}

#[test]
fn account_types_are_send_and_sync() {
    assert_send_sync::<Account>();
    assert_send_sync::<AccountManager>();
    assert_send_static::<SyncJob>();
    assert_send_static::<SyncDone>();
    assert_send_sync::<LoginFlow>();
    assert_send_static::<LoginDone>();
}

fn assert_send_static<T: Send + 'static>() {}
