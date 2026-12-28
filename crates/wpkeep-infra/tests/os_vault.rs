//! These use this computer's real vault, so each runs only when named. For
//! example: `cargo test -p wpkeep-infra --test os_vault -- --ignored keeps`
//! On Linux, `.github/linux-vault-checks.sh` prepares a vault for each one.
#![allow(clippy::unwrap_used)]

use wpkeep_core::contracts::{CredentialVault, ErrorCode, SecretBytes, SiteId, VaultStatus};
use wpkeep_infra::OsVault;

#[tokio::test]
#[ignore = "writes to the real vault of this computer"]
async fn the_real_vault_keeps_each_sites_key_apart() {
    let vault = OsVault::for_tests("keeps-keys-apart");
    let (a, b) = (SiteId::random(), SiteId::random());
    assert_eq!(vault.status().await, VaultStatus::Ready);
    assert_eq!(
        vault.get(a).await.unwrap_err().code,
        ErrorCode::CredentialNotFound
    );

    // Not valid text on purpose, because real keys are random bytes.
    vault
        .put(a, SecretBytes::new(vec![0xff; 32]))
        .await
        .unwrap();
    vault
        .put(b, SecretBytes::new(vec![0x00; 32]))
        .await
        .unwrap();
    vault
        .put(a, SecretBytes::new(vec![0xfe; 32]))
        .await
        .unwrap();
    let kept = OsVault::for_tests("keeps-keys-apart");
    assert_eq!(kept.get(a).await.unwrap().expose(), [0xfe; 32]);
    assert_eq!(kept.get(b).await.unwrap().expose(), [0x00; 32]);

    kept.delete(a).await.unwrap();
    kept.delete(a).await.unwrap();
    assert_eq!(
        vault.get(a).await.unwrap_err().code,
        ErrorCode::CredentialNotFound
    );
    assert_eq!(vault.get(b).await.unwrap().expose(), [0x00; 32]);
    kept.delete(b).await.unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs a locked vault"]
async fn a_locked_vault_is_reported() {
    let vault = OsVault::for_tests("locked");
    assert_eq!(vault.status().await, VaultStatus::Locked);
    let error = vault
        .put(SiteId::random(), SecretBytes::new(vec![1; 32]))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::VaultLocked);
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs a session without a vault"]
async fn a_missing_vault_is_reported() {
    let vault = OsVault::for_tests("missing");
    assert_eq!(vault.status().await, VaultStatus::Absent);
    let error = vault
        .put(SiteId::random(), SecretBytes::new(vec![1; 32]))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::VaultUnavailable);
}
