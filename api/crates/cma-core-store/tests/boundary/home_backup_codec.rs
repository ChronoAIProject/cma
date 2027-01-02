use cma_core_store::home_backups::codec::{
    backup_document, read_backup, read_schedule, schedule_document, signed,
};
use cma_core_store::home_backups::codec_rules::{
    backup_failure_name, backup_state_name, home_backup_envelope_matches, retention_class_name,
    schedule_state_name, stored_backup_failure, stored_backup_state, stored_retention_class,
    stored_schedule_state,
};
use cma_sandbox_domain::home_backup::*;
use cma_types::StoreError;
use mongodb::bson::{self, doc, Bson};
use serde::{de::DeserializeOwned, Serialize};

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
    use super::scripted_peer::Peer;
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

/// The derived enums that stored these names before.
mod derived {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum HomeBackupScheduleState {
        Active,
        Retiring,
        Erasing,
        Restoring,
        Closed,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum HomeBackupState {
        Requested,
        Creating,
        Ready,
        Failed,
        Expiring,
        Deleted,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum HomeBackupFailure {
        SourceChanged,
        CopyTimedOut,
        SourceUnavailable,
        CopyUnavailable,
        CopyMissing,
        CaptureCancelled,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum HomeBackupRetentionClass {
        Short,
        Hourly,
        Daily,
    }
}

fn old_name<T: Serialize>(value: T) -> String {
    match bson::serialize_to_bson(&value).unwrap() {
        Bson::String(name) => name,
        other => panic!("{other}"),
    }
}

#[test]
fn stored_names_are_written_as_before() {
    for (new, old) in [
        (
            HomeBackupScheduleState::Active,
            derived::HomeBackupScheduleState::Active,
        ),
        (
            HomeBackupScheduleState::Retiring,
            derived::HomeBackupScheduleState::Retiring,
        ),
        (
            HomeBackupScheduleState::Erasing,
            derived::HomeBackupScheduleState::Erasing,
        ),
        (
            HomeBackupScheduleState::Restoring,
            derived::HomeBackupScheduleState::Restoring,
        ),
        (
            HomeBackupScheduleState::Closed,
            derived::HomeBackupScheduleState::Closed,
        ),
    ] {
        let mut value = schedule();
        value.state = new;
        if let Ok(row) = schedule_document(&value) {
            assert_eq!(row.get_str("state").unwrap(), old_name(old));
        }
        assert_eq!(schedule_state_name(new), old_name(old));
        assert_eq!(stored_schedule_state(&old_name(old)), Some(new));
    }
    for (new, old) in [
        (
            HomeBackupState::Requested,
            derived::HomeBackupState::Requested,
        ),
        (
            HomeBackupState::Creating,
            derived::HomeBackupState::Creating,
        ),
        (HomeBackupState::Ready, derived::HomeBackupState::Ready),
        (HomeBackupState::Failed, derived::HomeBackupState::Failed),
        (
            HomeBackupState::Expiring,
            derived::HomeBackupState::Expiring,
        ),
        (HomeBackupState::Deleted, derived::HomeBackupState::Deleted),
    ] {
        assert_eq!(backup_state_name(new), old_name(old));
        assert_eq!(stored_backup_state(&old_name(old)), Some(new));
    }
    for (new, old) in [
        (
            HomeBackupFailure::SourceChanged,
            derived::HomeBackupFailure::SourceChanged,
        ),
        (
            HomeBackupFailure::CopyTimedOut,
            derived::HomeBackupFailure::CopyTimedOut,
        ),
        (
            HomeBackupFailure::SourceUnavailable,
            derived::HomeBackupFailure::SourceUnavailable,
        ),
        (
            HomeBackupFailure::CopyUnavailable,
            derived::HomeBackupFailure::CopyUnavailable,
        ),
        (
            HomeBackupFailure::CopyMissing,
            derived::HomeBackupFailure::CopyMissing,
        ),
        (
            HomeBackupFailure::CaptureCancelled,
            derived::HomeBackupFailure::CaptureCancelled,
        ),
    ] {
        assert_eq!(backup_failure_name(new), old_name(old));
        assert_eq!(stored_backup_failure(&old_name(old)), Some(new));
    }
    for (new, old) in [
        (
            HomeBackupRetentionClass::Short,
            derived::HomeBackupRetentionClass::Short,
        ),
        (
            HomeBackupRetentionClass::Hourly,
            derived::HomeBackupRetentionClass::Hourly,
        ),
        (
            HomeBackupRetentionClass::Daily,
            derived::HomeBackupRetentionClass::Daily,
        ),
    ] {
        assert_eq!(retention_class_name(new), old_name(old));
        assert_eq!(stored_retention_class(&old_name(old)), Some(new));
    }
}

/// The names that the derived reader accepted, and its refusal of every other form.
fn old_read<T: DeserializeOwned>(form: &Bson) -> Result<T, String> {
    #[derive(serde::Deserialize)]
    struct Row<T> {
        state: T,
    }
    bson::deserialize_from_document::<Row<T>>(doc! {"state": form.clone()})
        .map(|row| row.state)
        .map_err(|error| error.to_string())
}

/// The refusal text without the field path in front of it.
fn unknown(error: &str) -> Option<&str> {
    error.find("unknown variant").map(|at| &error[at..])
}

#[test]
fn stored_names_keep_both_forms_of_the_derived_reader() {
    let schedule_row = schedule_document(&schedule()).unwrap();
    let mut failed = backup();
    failed.state = HomeBackupState::Failed;
    failed.failure = Some(HomeBackupFailure::CopyMissing);
    let backup_row = backup_document(&failed).unwrap();
    let mut refused = 0;
    for name in [
        "active",
        "closed",
        "failed",
        "copy_missing",
        "daily",
        "Active",
        "other",
        "",
    ] {
        for form in [
            Bson::from(name),
            doc! {name: null}.into(),
            doc! {name: 1}.into(),
            Bson::Null,
        ] {
            let as_document = form.as_document().is_some();
            let mut row = schedule_row.clone();
            row.insert("state", form.clone());
            let old = old_read::<derived::HomeBackupScheduleState>(&form);
            let new = read_schedule(row);
            if old.is_ok() && as_document {
                // The reader takes the document form, then the strict record check refuses it.
                assert!(matches!(&new, Err(StoreError::Malformed(reason))
                    if reason == "home backup envelope disagrees with strict record"));
                refused += 1;
            } else {
                assert_eq!(new.is_ok(), old.is_ok(), "{form}");
            }
            if let (Err(StoreError::Malformed(new)), Err(old)) = (&new, &old) {
                assert_eq!(unknown(new), unknown(old), "{form}");
            }
            for (field, old) in [
                ("state", old_read::<derived::HomeBackupState>(&form).is_ok()),
                (
                    "failure",
                    form == Bson::Null || old_read::<derived::HomeBackupFailure>(&form).is_ok(),
                ),
                (
                    "class",
                    old_read::<derived::HomeBackupRetentionClass>(&form).is_ok(),
                ),
            ] {
                let mut row = backup_row.clone();
                if field == "class" {
                    row.get_document_mut("retention")
                        .unwrap()
                        .insert(field, form.clone());
                } else {
                    row.insert(field, form.clone());
                }
                let decoded = !matches!(read_backup(row), Err(StoreError::Malformed(reason))
                    if reason != "home backup envelope disagrees with strict record"
                        && !reason.starts_with("invalid home backup"));
                assert_eq!(decoded, old, "{field} {form}");
            }
        }
    }
    // Two known names, each with two contents.
    assert_eq!(refused, 4);
}
