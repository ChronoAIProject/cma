use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupCustody, HomeBackupCut, HomeBackupDeletionMode, HomeBackupError,
    HomeBackupFailure, HomeBackupLease, HomeBackupRetention, HomeBackupRetentionClass,
    HomeBackupSource, HomeBackupState, HomeBackupStorage,
};

const NOW: &str = "2026-11-17T00:00:00Z";

fn failed_backup() -> HomeBackup {
    HomeBackup {
        id: "hb-sandbox-fixture-2".into(),
        sandbox_id: "sandbox-fixture".into(),
        epoch: 2,
        source: HomeBackupSource {
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            runtime_generation: 3,
            runtime_version: "fixture-image".into(),
            boot_id: "fixture-boot".into(),
        },
        cut: HomeBackupCut {
            requested_at: "2026-11-16T00:00:00Z".into(),
            source_creation_time: Some("2026-11-16T00:00:02Z".into()),
            ready_at: None,
        },
        storage: HomeBackupStorage {
            snapshot_name: "capture-fixture".into(),
            snapshot_class: "retain-fixture".into(),
            source_reference: Some("handle-fixture".into()),
            restore_size_bytes: Some(64),
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: Some("key-fixture".into()),
            auth_key_ids: vec!["auth-one".into(), "auth-two".into()],
        },
        retention: HomeBackupRetention {
            class: HomeBackupRetentionClass::Daily,
            expires_at: NOW.into(),
        },
        state: HomeBackupState::Failed,
        restore_pins: 0,
        lease: None,
        next_fence: 5,
        revision: 7,
        failure: Some(HomeBackupFailure::CopyTimedOut),
        erasure: None,
    }
}

fn next_lease() -> HomeBackupLease {
    HomeBackupLease {
        holder: "fixture:00000000-0000-0000-0000-000000000000".into(),
        token: "00000000-0000-0000-0000-000000000001".into(),
        fence: 5,
        expires_at: "2026-11-17T00:01:00Z".into(),
    }
}

#[test]
fn deletion_claim_keeps_the_record_and_advances_both_counters() {
    let record = failed_backup();
    let lease = next_lease();
    let mut expected = record.clone();
    expected.state = HomeBackupState::Expiring;
    expected.next_fence = 6;
    expected.revision = 8;
    expected.lease = Some(lease.clone());

    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, lease),
        Ok(expected)
    );
    assert_eq!(record, failed_backup());
}

#[test]
fn deletion_claim_refusal_precedence_and_independent_counter_limits() {
    let record = failed_backup();
    let mut malformed = next_lease();
    malformed.expires_at = "malformed".into();
    malformed.fence += 1;
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, malformed.clone()),
        Err(HomeBackupError::Conflict)
    );
    malformed.fence = record.next_fence;
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, malformed),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );

    let mut invalid_token = next_lease();
    invalid_token.token = "malformed".into();
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, invalid_token),
        Err(HomeBackupError::Invalid("invalid lease token"))
    );

    let mut exhausted_fence = record.clone();
    exhausted_fence.next_fence = i64::MAX as u64;
    let mut matching_lease = next_lease();
    matching_lease.fence = exhausted_fence.next_fence;
    assert_eq!(
        exhausted_fence.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, matching_lease),
        Err(HomeBackupError::Exhausted)
    );

    let mut exhausted_revision = record;
    exhausted_revision.revision = i64::MAX as u64;
    assert_eq!(
        exhausted_revision.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, next_lease()),
        Err(HomeBackupError::Exhausted)
    );
    let mut expired = next_lease();
    expired.expires_at = NOW.into();
    assert_eq!(
        exhausted_revision.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, expired),
        Err(HomeBackupError::Conflict)
    );
}

#[test]
fn deletion_takeover_requires_the_retained_lease_to_expire() {
    let mut record = failed_backup();
    record.state = HomeBackupState::Expiring;
    let mut prior = next_lease();
    prior.fence = record.next_fence - 1;
    record.lease = Some(prior.clone());
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Erasure, NOW, next_lease()),
        Err(HomeBackupError::Conflict)
    );

    prior.expires_at = NOW.into();
    record.lease = Some(prior);
    let mut expected = record.clone();
    expected.next_fence += 1;
    expected.revision += 1;
    expected.lease = Some(next_lease());
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Erasure, NOW, next_lease()),
        Ok(expected)
    );
}

#[test]
fn orphan_inventory_restart_uses_original_errors() {
    use cma_sandbox_domain::home_backup::orphan_inventory_requires_restart;

    for (error, restart) in [
        (HomeBackupError::Conflict, true),
        (HomeBackupError::Invalid("malformed listing"), true),
        (HomeBackupError::Exhausted, false),
        (HomeBackupError::Unavailable, false),
        (HomeBackupError::CommitUnknown, false),
    ] {
        assert_eq!(
            orphan_inventory_requires_restart(&error),
            restart,
            "{error:?}"
        );
    }
}
