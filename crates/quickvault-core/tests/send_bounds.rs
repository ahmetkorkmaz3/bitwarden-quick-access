//! Compile-time checks: the async API can run on a multi-threaded runtime (its futures are
//! `Send`) and the account types can move between threads. Nothing here runs a future.

use quickvault_core::account::{Account, AccountManager, SyncDone, SyncJob};
use quickvault_core::api::identity::TokenResponse;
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

#[test]
fn account_types_are_send_and_sync() {
    assert_send_sync::<Account>();
    assert_send_sync::<AccountManager>();
    assert_send_static::<SyncJob>();
    assert_send_static::<SyncDone>();
}

fn assert_send_static<T: Send + 'static>() {}
