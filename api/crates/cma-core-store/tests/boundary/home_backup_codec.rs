use cma_core_store::home_backups::codec::{
    backup_document, read_backup, read_schedule, schedule_document, signed,
};
use cma_core_store::home_backups::codec_rules::home_backup_envelope_count_matches;
use cma_sandbox_domain::home_backup::*;
use cma_types::StoreError;
use mongodb::bson::Bson;

fn schedule() -> HomeBackupSchedule {
    HomeBackupSchedule {
        id: "sbx_fixture".into(),
        home: HomeBackupHome {
            mode: "full_home".into(),
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            source_reference: Some("volume-fixture".into()),
        },
        state: HomeBackupScheduleState::Active,
        next_due_at: "2026-11-16T00:00:00Z".into(),
        last_ready_at: None,
        last_ready_backup_id: None,
        lease: None,
        next_fence: 1,
        in_flight: None,
        revision: 1,
    }
}

fn backup() -> HomeBackup {
    HomeBackup {
        id: "hb-sbx_fixture-1".into(),
        sandbox_id: "sbx_fixture".into(),
        epoch: 1,
        source: HomeBackupSource {
            home_source_id: "source-fixture".into(),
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
            snapshot_name: "capture-1".into(),
            snapshot_class: "retain-fixture".into(),
            source_reference: Some("volume-fixture".into()),
            restore_size_bytes: None,
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: None,
            auth_key_ids: vec![],
        },
        retention: HomeBackupRetention {
            class: HomeBackupRetentionClass::Daily,
            expires_at: "2026-11-17T00:00:00Z".into(),
        },
        state: HomeBackupState::Ready,
        restore_pins: 0,
        lease: None,
        next_fence: 1,
        revision: 1,
        failure: None,
        erasure: None,
    }
}

#[test]
fn record_version_requires_the_historical_bson_width() {
    let record = schedule();
    let row = schedule_document(&record).unwrap();
    assert_eq!(row.get("document_schema_version"), Some(&Bson::Int32(1)));
    assert_eq!(read_schedule(row.clone()).unwrap(), record);
    let mut future = row.clone();
    future.insert("document_schema_version", 2_i32);
    assert!(matches!(read_schedule(future),
        Err(StoreError::Malformed(reason)) if reason == "unsupported home backup schedule schema"));
    let mut widened = row;
    widened.insert("document_schema_version", 1_i64);
    assert!(matches!(
        read_schedule(widened),
        Err(StoreError::Malformed(_))
    ));
}

#[test]
fn record_requires_the_exact_envelope_identity() {
    let record = schedule();
    let mut row = schedule_document(&record).unwrap();
    assert_eq!(row.get_str("_id").unwrap(), "sbx_fixture");
    assert_eq!(read_schedule(row.clone()).unwrap(), record);
    row.insert("_id", "sbx_other");
    assert!(matches!(read_schedule(row),
        Err(StoreError::Malformed(reason)) if reason == "schedule id disagrees with _id"));
}

#[test]
fn exact_envelope_rejects_changed_record_fields() {
    let record = schedule();
    let row = schedule_document(&record).unwrap();
    assert!(home_backup_envelope_count_matches(row.len(), row.len()));
    assert_eq!(read_schedule(row.clone()).unwrap(), record);

    let mut missing_optional = row.clone();
    assert_eq!(missing_optional.remove("lease"), Some(Bson::Null));
    assert!(!home_backup_envelope_count_matches(
        missing_optional.len(),
        row.len()
    ));
    assert!(
        matches!(read_schedule(missing_optional), Err(StoreError::Malformed(reason))
        if reason == "home backup envelope disagrees with strict record")
    );

    let mut changed_bson_width = row;
    changed_bson_width.insert("revision", 1_i32);
    assert!(
        matches!(read_schedule(changed_bson_width), Err(StoreError::Malformed(reason))
        if reason == "home backup envelope disagrees with strict record")
    );
}

#[test]
fn restore_pins_preserve_exact_unsigned_width() {
    let value = backup();
    let mut row = backup_document(&value).unwrap();
    assert_eq!(row.get_i64("restore_pins").unwrap(), 0);
    assert_eq!(read_backup(row.clone()).unwrap(), value);
    row.insert("restore_pins", i64::from(u32::MAX));
    assert_eq!(read_backup(row.clone()).unwrap().restore_pins, u32::MAX);
    for bad in [-1, i64::from(u32::MAX) + 1] {
        row.insert("restore_pins", bad);
        assert!(
            matches!(read_backup(row.clone()), Err(StoreError::Malformed(reason))
            if reason == "out of range integral type conversion attempted")
        );
    }
    assert_eq!(signed(i64::MAX as u64).unwrap(), i64::MAX);
    assert!(matches!(signed(i64::MAX as u64 + 1),
        Err(StoreError::Malformed(reason)) if reason == "fence exceeds signed storage range"));
}
