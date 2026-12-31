use cma_core_store::home_backups::codec::{
    backup_document, read_backup, read_schedule, schedule_document, signed,
};
use cma_core_store::home_backups::codec_rules::home_backup_envelope_matches;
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
    assert!(home_backup_envelope_matches(
        2,
        2,
        &[Some(true), Some(true)]
    ));
    assert!(!home_backup_envelope_matches(2, 2, &[Some(true), None]));
    assert!(!home_backup_envelope_matches(
        2,
        2,
        &[Some(true), Some(false)]
    ));
    assert!(!home_backup_envelope_matches(2, 2, &[Some(true)]));
    assert_eq!(read_schedule(row.clone()).unwrap(), record);

    let mut missing_optional = row.clone();
    assert_eq!(missing_optional.remove("lease"), Some(Bson::Null));
    assert!(
        matches!(read_schedule(missing_optional), Err(StoreError::Malformed(reason))
        if reason == "home backup envelope disagrees with strict record")
    );

    let mut renamed = row.clone();
    renamed.remove("lease");
    renamed.insert("renamed_lease", Bson::Null);
    assert_eq!(renamed.len(), row.len());
    assert!(matches!(
        read_schedule(renamed),
        Err(StoreError::Malformed(_))
    ));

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

#[test]
fn validation_error_keeps_the_domain_message() {
    let mut invalid = schedule();
    invalid.revision = 0;
    let expected = invalid.validate().unwrap_err().to_string();
    assert!(matches!(schedule_document(&invalid),
        Err(StoreError::Malformed(reason)) if reason == expected));
}

#[test]
fn wire_records_keep_original_state_and_optional_tags() {
    let retiring = schedule().retiring().unwrap();
    let row = schedule_document(&retiring).unwrap();
    assert_eq!(row.get_str("state").unwrap(), "retiring");
    assert_eq!(read_schedule(row).unwrap(), retiring);

    let mut failed = backup();
    failed.state = HomeBackupState::Failed;
    failed.failure = Some(HomeBackupFailure::CopyMissing);
    let row = backup_document(&failed).unwrap();
    assert_eq!(row.get_str("state").unwrap(), "failed");
    assert_eq!(row.get_str("failure").unwrap(), "copy_missing");
    assert_eq!(
        row.get_document("retention")
            .unwrap()
            .get_str("class")
            .unwrap(),
        "daily"
    );
    assert_eq!(read_backup(row).unwrap(), failed);

    let mut deleted = backup();
    deleted.state = HomeBackupState::Deleted;
    deleted.erasure = Some(HomeBackupErasure {
        erased_at: "2026-11-17T00:00:00Z".into(),
        receipt: "fixture-erasure".into(),
    });
    let row = backup_document(&deleted).unwrap();
    assert_eq!(row.get_str("state").unwrap(), "deleted");
    assert_eq!(
        row.get_document("erasure")
            .unwrap()
            .get_str("receipt")
            .unwrap(),
        "fixture-erasure"
    );
    assert_eq!(read_backup(row).unwrap(), deleted);
}

#[test]
fn counters_keep_their_value_or_the_original_refusal() {
    assert_eq!(signed(0).unwrap(), 0);
    assert_eq!(signed(i64::MAX as u64).unwrap(), i64::MAX);
    let refused = signed(i64::MAX as u64 + 1).unwrap_err().to_string();
    assert!(
        refused.ends_with("fence exceeds signed storage range"),
        "{refused}"
    );

    let mut row = schedule_document(&schedule()).unwrap();
    assert_eq!(read_schedule(row.clone()).unwrap().revision, 1);
    row.insert("revision", -1_i64);
    let refused = read_schedule(row).unwrap_err().to_string();
    assert!(
        refused.ends_with("out of range integral type conversion attempted"),
        "{refused}"
    );
}

#[tokio::test]
async fn only_a_transient_reply_is_a_conflict() {
    use super::mongo_peer::Peer;
    use cma_core_store::home_backups::retirement::retire_schedule;
    use mongodb::bson::doc;

    let transient = "TransientTransactionError";
    let unknown = "UnknownTransactionCommitResult";
    for (labels, expected) in [
        (vec![transient], HomeBackupError::Conflict),
        (vec![], HomeBackupError::Unavailable),
        (vec![transient, unknown], HomeBackupError::Unavailable),
    ] {
        let reply = doc! {"ok": 0, "code": 112, "errmsg": "fixture", "errorLabels": labels};
        let peer = Peer::start([reply]).await;
        let schedules = peer.client.database("peer").collection("schedules");
        let refused = retire_schedule(&schedules, &schedule()).await.unwrap_err();
        assert_eq!(refused, expected);
        assert_eq!(peer.commands().len(), 1);
    }
}
