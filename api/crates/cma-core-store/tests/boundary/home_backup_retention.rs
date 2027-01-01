use cma_core_store::home_backups::retention_rules::{
    home_backup_history_cutoff, home_backup_history_query_limit, home_backup_history_row_allowed,
    home_backup_retention_target, HomeBackupRetentionTarget,
};
use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupCustody, HomeBackupCut, HomeBackupError, HomeBackupRetention,
    HomeBackupRetentionClass, HomeBackupSource, HomeBackupState, HomeBackupStorage,
};

#[test]
fn history_includes_the_complete_first_singapore_day() {
    assert_eq!(home_backup_history_cutoff(0), 0);
    assert_eq!(home_backup_history_cutoff(2_649_599), 0);
    assert_eq!(home_backup_history_cutoff(2_649_600), 57_600);
    assert_eq!(home_backup_history_cutoff(2_736_011), 144_000);
    let earliest = u64::MAX - 30 * 86_400;
    let original_cutoff = ((earliest + 8 * 3600) / 86_400 * 86_400) - 8 * 3600;
    assert_eq!(home_backup_history_cutoff(u64::MAX), original_cutoff);
}

#[test]
fn history_refuses_the_first_row_past_4096() {
    assert!(home_backup_history_row_allowed(0));
    assert!(home_backup_history_row_allowed(4095));
    assert!(!home_backup_history_row_allowed(4096));
    assert!(!home_backup_history_row_allowed(4097));
}

#[test]
fn history_query_observes_one_over_the_bound() {
    assert_eq!(home_backup_history_query_limit(), 4097);
}

#[test]
fn only_changed_ready_rows_are_rewritten() {
    let row = HomeBackup {
        id: "hb-sbx_fixture-1".into(),
        sandbox_id: "sbx_fixture".into(),
        epoch: 1,
        source: HomeBackupSource {
            home_source_id: "volume-fixture".into(),
            home_identity: "home-fixture".into(),
            runtime_generation: 1,
            runtime_version: "fixture-image".into(),
            boot_id: "fixture-boot".into(),
        },
        cut: HomeBackupCut {
            requested_at: "2026-11-16T00:00:00Z".into(),
            source_creation_time: Some("2026-11-16T00:00:00Z".into()),
            ready_at: Some("2026-11-16T00:00:00Z".into()),
        },
        storage: HomeBackupStorage {
            snapshot_name: "fixture-snapshot".into(),
            snapshot_class: "fixture-class".into(),
            source_reference: Some("fixture-reference".into()),
            restore_size_bytes: None,
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: None,
            auth_key_ids: vec![],
        },
        retention: HomeBackupRetention {
            class: HomeBackupRetentionClass::Short,
            expires_at: "2026-11-16T01:00:00Z".into(),
        },
        state: HomeBackupState::Ready,
        restore_pins: 0,
        lease: None,
        next_fence: 1,
        revision: 3,
        failure: None,
        erasure: None,
    };
    let incoming = "hb-sbx_fixture-2";
    let new_class = HomeBackupRetention {
        class: HomeBackupRetentionClass::Hourly,
        ..row.retention.clone()
    };
    let new_expiry = HomeBackupRetention {
        expires_at: "2026-11-17T00:00:00Z".into(),
        ..row.retention.clone()
    };
    let other = HomeBackup {
        id: "hb-sbx_fixture-3".into(),
        epoch: 3,
        ..row.clone()
    };
    let history = [other, row];
    let row = &history[1];
    assert!(matches!(
        home_backup_retention_target(incoming, incoming, &history, &new_class),
        Ok(HomeBackupRetentionTarget::Incoming)
    ));
    assert!(matches!(
        home_backup_retention_target("missing", incoming, &history, &new_class),
        Err(HomeBackupError::Conflict)
    ));
    assert!(matches!(
        home_backup_retention_target(&row.id, incoming, &history, &row.retention),
        Ok(HomeBackupRetentionTarget::Skip)
    ));
    for selected in [&new_class, &new_expiry] {
        assert!(matches!(
            home_backup_retention_target(&row.id, incoming, &history, selected),
            Ok(HomeBackupRetentionTarget::Replace(exact)) if std::ptr::eq(exact, row)
        ));
    }
    let retained = HomeBackup {
        state: HomeBackupState::Expiring,
        ..row.clone()
    };
    let id = retained.id.clone();
    assert!(matches!(
        home_backup_retention_target(&id, incoming, &[retained], &new_class),
        Ok(HomeBackupRetentionTarget::Skip)
    ));
}
