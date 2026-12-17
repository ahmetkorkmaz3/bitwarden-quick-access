//! The bridge against a local Vaultwarden (`QV_VAULTWARDEN_URL`, see
//! scripts/vaultwarden-up.sh). Skips when the variable is not set.

#[path = "../../quickvault-core/tests/common/mod.rs"]
mod common;

use quickvault_ffi::{FieldKey, Login, LoginStep, Purpose, ServerChoice, Vault, VaultError};

#[tokio::test(flavor = "multi_thread")]
async fn login_then_search_then_reveal() {
    let Some(base) = common::vaultwarden_url() else {
        return;
    };
    let user = common::register_test_user(&base).await;
    common::create_cipher(&base, &user.access_token, &user.user_key, "QV Bridge", None).await;

    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::new(dir.path().to_string_lossy().into_owned()).unwrap();
    let server = ServerChoice::SelfHosted {
        url: base.to_string(),
    };
    let login = Login::new(vault.clone(), server.clone()).unwrap();
    let step = login
        .start_password(user.email.clone(), user.password.clone())
        .await
        .unwrap();
    assert_eq!(step, LoginStep::Done);
    let id = login.finish().await.unwrap();
    // The login is used up.
    assert_eq!(login.step().await, None);
    assert!(matches!(
        login.finish().await,
        Err(VaultError::Other { .. })
    ));

    let accounts = vault.accounts();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, id);
    assert!(accounts[0].unlocked);
    assert_eq!(accounts[0].server_label, base.host_str().unwrap());

    let rows = vault.search("QV Bridge".into(), None, 10);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].item.account_id, id);
    assert_eq!(rows[0].first_host.as_deref(), Some("example.test"));
    let password = vault
        .reveal(rows[0].item.clone(), FieldKey::Password, Purpose::Copy)
        .unwrap();
    assert_eq!(password, "hunter2");

    // A sync of the new account works and changes nothing.
    let report = vault.clone().sync(id.clone()).await.unwrap();
    assert_eq!(report.items, 1);

    // The same user again is refused; the first account stays.
    let again = Login::new(vault.clone(), server).unwrap();
    again
        .start_password(user.email.clone(), user.password.clone())
        .await
        .unwrap();
    assert_eq!(again.finish().await, Err(VaultError::AccountExists));
    assert_eq!(vault.accounts().len(), 1);

    // A new login of the same user on this Mac resumes the session.
    let resume = Login::new(
        vault.clone(),
        ServerChoice::SelfHosted {
            url: base.to_string(),
        },
    )
    .unwrap();
    resume
        .start_password(user.email.clone(), user.password.clone())
        .await
        .unwrap();
    vault.resume_session(id.clone(), resume).await.unwrap();
    vault.clone().sync(id).await.unwrap();
}
