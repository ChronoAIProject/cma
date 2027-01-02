#[path = "boundary/agent_access_owner_authority.rs"]
mod agent_access_owner_authority;
#[path = "boundary/agent_access_worker.rs"]
mod agent_access_worker;
#[path = "boundary/agent_creation.rs"]
mod agent_creation;
#[path = "boundary/agent_first_command.rs"]
mod agent_first_command;
#[path = "boundary/agent_log_capture_rules.rs"]
mod agent_log_capture_rules;
#[path = "boundary/agent_log_events.rs"]
mod agent_log_events;
#[path = "boundary/agent_log_strand_c.rs"]
mod agent_log_strand_c;
#[path = "boundary/bson_values.rs"]
mod bson_values;
#[path = "boundary/cancel_output_revisions.rs"]
mod cancel_output_revisions;
#[path = "boundary/checkpoint_capture.rs"]
mod checkpoint_capture;
#[path = "boundary/child_writer_claim_diagnostics.rs"]
mod child_writer_claim_diagnostics;
#[path = "boundary/child_writer_claims.rs"]
mod child_writer_claims;
#[path = "boundary/command_control_resources.rs"]
mod command_control_resources;
#[path = "boundary/initial_worktree_claim.rs"]
mod initial_worktree_claim;
#[path = "boundary/joined_evidence.rs"]
mod joined_evidence;
#[path = "boundary/legacy_work_step.rs"]
mod legacy_work_step;
#[path = "boundary/reconciliation_reason.rs"]
mod reconciliation_reason;
#[path = "boundary/restart_acceptance_receipt.rs"]
mod restart_acceptance_receipt;
#[path = "boundary/sandbox_events.rs"]
mod sandbox_events;
#[path = "boundary/turn_timeout_discovery.rs"]
mod turn_timeout_discovery;
#[path = "boundary/turn_timeout_publication.rs"]
mod turn_timeout_publication;
#[path = "boundary/turn_timeout_purge.rs"]
mod turn_timeout_purge;

#[path = "boundary/command_review_bounds.rs"]
mod command_review_bounds;
#[path = "boundary/compared.rs"]
mod compared;
#[path = "boundary/guarded.rs"]
mod guarded;
#[path = "boundary/store_errors.rs"]
mod store_errors;

#[path = "boundary/executing_home_recovery.rs"]
mod executing_home_recovery;
#[path = "boundary/reconcile_head_lookup.rs"]
mod reconcile_head_lookup;

#[path = "boundary/pool_claim_parent.rs"]
mod pool_claim_parent;

#[path = "boundary/sandbox_colors.rs"]
mod sandbox_colors;

#[path = "boundary/sandbox_event_storage.rs"]
mod sandbox_event_storage;
#[path = "boundary/sandbox_records.rs"]
mod sandbox_records;

#[path = "boundary/retirement_log_tail.rs"]
mod retirement_log_tail;
#[path = "boundary/sandbox_transaction_validation.rs"]
mod sandbox_transaction_validation;

#[path = "boundary/creation_startup.rs"]
mod creation_startup;

#[path = "boundary/creation_settlement.rs"]
mod creation_settlement;

#[path = "boundary/creation_expiry.rs"]
mod creation_expiry;

#[path = "boundary/strand_c.rs"]
mod strand_c;

use cma_core_store::{
    admission_retry::AdmissionRetries,
    agent_log_segments::{self, read_format},
    retirement_archive::{
        compatible_historical_record, evidence::pending, DatabaseRecord, ExclusionReceipt,
        Manifest, Request, Root, REFUSED,
    },
    rules::{admission_delay, commit_plan, CommitObservation, CommitPlan},
    title_retry, transaction_page,
    transaction_terminal::quarantine_metrics::{CleanupTaskGuard, QuarantineMetrics},
};
use futures_util::stream;
use layer3_adapter::permanent_custody::{digest, ObjectReceipt};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document};
use serde_json::json;
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

fn archive_request() -> Request {
    Request {
        format: 1,
        operation_id: "00000000-0000-4000-8000-000000000001".into(),
        sandbox_id: "sandbox-a".into(),
        expected_revision: 1,
        source_sha256: "a".repeat(64),
        retirement_intent_sha256: "b".repeat(64),
        home_identity: "home-a".into(),
        cohort_sha256: "c".repeat(64),
        epoch: 3,
        roots: [
            ("home", "/fixture/home", 10),
            ("state", "/fixture/state", 11),
            ("transfer", "/fixture/transfer", 12),
        ]
        .into_iter()
        .map(|(role, path, inode)| Root {
            role: role.into(),
            path: path.into(),
            device: 1,
            inode,
        })
        .collect(),
        exclusion_receipt: "/fixture/exclusion.json".into(),
        exclusion_sha256: "d".repeat(64),
    }
}

#[test]
fn archive_request_requires_unique_pinned_primary_roots() {
    let mut request = archive_request();
    assert_eq!(request.validate(), Ok(()));
    for (role, path, inode) in [
        ("home", "/fixture/duplicate", 12),
        ("attachments", "/fixture/attachments", 12),
        ("backup", "/fixture/backup", 12),
        ("transfer", "fixture/transfer", 12),
        ("transfer", "/fixture/other/../transfer", 12),
        ("transfer", "/fixture/transfer", 0),
    ] {
        request.roots[2] = Root {
            role: role.into(),
            path: path.into(),
            device: 1,
            inode,
        };
        assert_eq!(request.validate(), Err(REFUSED), "{role} {path} {inode}");
    }

    let mut request = archive_request();
    request.roots.push(Root {
        role: "attachments".into(),
        path: "/fixture/attachments".into(),
        device: 1,
        inode: 13,
    });
    assert_eq!(request.validate(), Ok(()));
    request.roots[3].role = "home".into();
    assert_eq!(request.validate(), Err(REFUSED));
    request.roots[3].role = "attachments".into();
    request.roots[3].path = "/fixture/outside/../attachments".into();
    assert_eq!(request.validate(), Err(REFUSED));
    request.roots[3].path = "/fixture/attachments".into();
    request.roots[0].path = "/fixture/outside/../home".into();
    assert_eq!(request.validate(), Err(REFUSED));
}

#[test]
fn archive_request_binds_its_operation_and_exclusion_authority() {
    let mut unicode = archive_request();
    unicode.sandbox_id = "Straße".into();
    assert_eq!(unicode.validate(), Ok(()));
    unicode.sandbox_id = "sandbox\u{009f}".into();
    assert_eq!(unicode.validate(), Err(REFUSED));
    unicode.sandbox_id = "a".into();
    unicode.roots.resize(17, unicode.roots[0].clone());
    assert_eq!(unicode.validate(), Err(REFUSED));

    let mut request = archive_request();
    request.sandbox_id = "é".repeat(256);
    assert_eq!(request.validate(), Ok(()));

    let valid = serde_json::to_value(&request).unwrap();
    for (field, value) in [
        ("format", json!(2)),
        (
            "operation_id",
            json!("00000000-0000-0000-0000-000000000000"),
        ),
        (
            "operation_id",
            json!("A0000000-0000-4000-8000-000000000001"),
        ),
        ("operation_id", json!("00000000000040008000000000000001")),
        ("sandbox_id", json!("é".repeat(257))),
        ("home_identity", json!("")),
        ("home_identity", json!("home\u{85}identity")),
        ("expected_revision", json!(0)),
        ("epoch", json!(0)),
        ("source_sha256", json!("A".repeat(64))),
        ("retirement_intent_sha256", json!("b".repeat(63))),
        ("cohort_sha256", json!("c".repeat(65))),
        ("exclusion_sha256", json!("g".repeat(64))),
        ("exclusion_receipt", json!("fixture/exclusion.json")),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = value;
        let decoded: Request = serde_json::from_value(invalid).unwrap();
        assert_eq!(decoded.validate(), Err(REFUSED), "{field}");
    }
}

#[test]
fn exclusion_receipt_requires_the_original_roots_and_all_authority_fields() {
    let request = archive_request();
    assert_eq!(request.validate(), Ok(()));
    use cma_core_store::retirement_archive::hash;

    let expected = "4706875386cb1cef346752a350b4f63a9593b15790d789ddc603712671903dae";
    assert_eq!(request.roots_sha256().unwrap(), expected);
    assert!(hash(expected));
    assert!(!hash(&expected.to_ascii_uppercase()));
    assert!(!hash(&expected[..63]));

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;

        let mut invalid = request.clone();
        invalid.roots[0].path = std::ffi::OsString::from_vec(vec![b'/', 0xff]).into();
        assert_eq!(invalid.roots_sha256(), Err(REFUSED));
    }

    let receipt = json!({
        "format": 1,
        "operation_id": "00000000-0000-4000-8000-000000000001",
        "sandbox_id": "sandbox-a",
        "source_sha256": "a".repeat(64),
        "cohort_sha256": "c".repeat(64),
        "home_identity": "home-a",
        "roots_sha256": expected,
        "epoch": 3,
        "qualified_at": "2026-01-01T00:00:00Z",
        "expires_at": "2026-01-02T00:00:00Z",
        "writer_matrix_sha256": "e".repeat(64),
        "provider_finality_sha256": "f".repeat(64),
        "physical_fence_sha256": "0".repeat(64),
        "retirement_intent_sha256": "b".repeat(64),
    });
    let require = |value, now| {
        let receipt: ExclusionReceipt = serde_json::from_value(value).unwrap();
        receipt.require(&request, now)
    };
    let last_second = "2026-01-01T23:59:59Z";
    assert_eq!(require(receipt.clone(), last_second), Ok(()));
    assert_eq!(
        require(receipt.clone(), "2026-01-02T00:00:00Z"),
        Err(REFUSED)
    );
    for (field, bad) in [
        ("format", json!(2)),
        (
            "operation_id",
            json!("00000000-0000-4000-8000-000000000002"),
        ),
        ("sandbox_id", json!("sandbox-b")),
        ("source_sha256", json!("9".repeat(64))),
        ("cohort_sha256", json!("9".repeat(64))),
        ("home_identity", json!("home-b")),
        ("roots_sha256", json!("9".repeat(64))),
        ("epoch", json!(4)),
        ("retirement_intent_sha256", json!("9".repeat(64))),
        ("expires_at", json!("2026-01-02T00:00:01Z")),
        ("writer_matrix_sha256", json!("E".repeat(64))),
        ("provider_finality_sha256", json!("F".repeat(64))),
        ("physical_fence_sha256", json!("0".repeat(63))),
    ] {
        let mut changed = receipt.clone();
        changed[field] = bad;
        assert_eq!(require(changed, last_second), Err(REFUSED), "{field}");
    }
}

#[test]
fn title_metadata_and_segment_discriminators_preserve_bson_types() {
    let old = title_retry::read(&doc! {"title_attempted":true}).unwrap();
    assert_eq!(old.attempts, 0);
    assert_eq!(old.next_at, None);
    assert!(old.eligible(DateTime::from_millis(0)));

    let retry = title_retry::read(&doc! {
        "title_attempt_count": 3_i64,
        "title_next_attempt_at": DateTime::from_millis(99),
        "title_settled": false,
    })
    .unwrap();
    assert!(!retry.eligible(DateTime::from_millis(98)));
    assert!(retry.eligible(DateTime::from_millis(99)));
    for value in [
        doc! { "title_attempt_count": 4_i32 },
        doc! { "title_attempt_count": 1.0 },
    ] {
        assert!(title_retry::read(&value).is_err());
    }

    assert_eq!(
        read_format(&doc! {"document_schema_version": 1_i32}).unwrap(),
        None
    );
    assert!(read_format(&doc! {
        "document_schema_version": 1_i64, "agent_log_incarnation": null,
    })
    .is_err());
    let incarnation = "a".repeat(64);
    let segmented = doc! {
        "document_schema_version": 2_i64,
        "agent_log_format": "segmented_v1",
        "agent_log_incarnation": &incarnation,
        "agent_log_head_revision": 1_i64,
    };
    assert_eq!(
        read_format(&segmented).unwrap(),
        Some((incarnation.as_str(), 1))
    );
    let mut wrong_revision = segmented.clone();
    wrong_revision.insert("agent_log_head_revision", 1_i32);
    assert!(read_format(&wrong_revision).is_err());
    assert_eq!(agent_log_segments::MAX_SEQUENCE, 9_007_199_254_740_991);
}

#[test]
fn segment_head_accepts_only_the_predecessor_shape_for_its_ordinal() {
    let first = doc! {
        "_id": "agt_fixture", "format_version": 1_i64, "incarnation": "a".repeat(64),
        "revision": 1_i64, "active_ordinal": 0_i64, "active_start_seq": 1_i64,
        "last_seq": 1_i64, "active_count": 1_i64, "active_bytes": 12_i64,
        "previous_seal": Bson::Null, "lifetime_count": 1_i64, "lifetime_bytes": 12_i64,
        "projection_format": 1_i64, "evidence_generation": "initial", "projection_through": 1_i64,
        "migration_id": "2026-11-05-am-log-segment-readers-v1", "required_reader": "agent_log_segments_v1",
    };
    let digest = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![0x42; 32],
    };
    assert_eq!(
        agent_log_segments::Head::read(first.clone())
            .unwrap()
            .previous_seal,
        None
    );
    let mut no_active_bytes = first.clone();
    no_active_bytes.insert("active_bytes", 0_i64);
    no_active_bytes.insert("lifetime_bytes", 0_i64);
    assert!(agent_log_segments::Head::read(no_active_bytes).is_err());
    let mut missing = first.clone();
    missing.remove("previous_seal");
    assert!(agent_log_segments::Head::read(missing).is_err());
    let mut unexpected = first.clone();
    unexpected.insert("previous_seal", digest.clone());
    assert!(agent_log_segments::Head::read(unexpected).is_err());

    let mut next = first;
    next.extend(doc! {
        "active_ordinal": 1_i64, "active_start_seq": 2_i64, "last_seq": 2_i64,
        "lifetime_count": 2_i64, "lifetime_bytes": 24_i64, "projection_through": 2_i64,
        "previous_seal": digest.clone(),
    });
    assert_eq!(
        agent_log_segments::Head::read(next.clone())
            .unwrap()
            .previous_seal,
        Some(digest)
    );
    for (subtype, len) in [
        (BinarySubtype::UserDefined(0x80), 32),
        (BinarySubtype::Generic, 31),
        (BinarySubtype::Generic, 33),
    ] {
        let mut invalid = next.clone();
        invalid.insert(
            "previous_seal",
            Binary {
                subtype,
                bytes: vec![0x42; len],
            },
        );
        assert!(agent_log_segments::Head::read(invalid).is_err());
    }
    next.insert("previous_seal", Bson::Null);
    assert!(agent_log_segments::Head::read(next).is_err());
}

#[test]
fn archive_hold_and_commit_observations_refuse_unproved_release() {
    let ordinary = doc! {"record":{"lifecycle":{}}};
    assert_eq!(
        pending(&ordinary, |_, _, _| panic!("no source proof requested")),
        Ok(false)
    );
    let mut orphan = ordinary.clone();
    orphan.insert("retirement_archive_manifest_v1", mongodb::bson::Bson::Null);
    assert_eq!(
        pending(&orphan, |_, _, _| panic!("dangling marker must refuse")),
        Err("retirement archive command refused or incomplete; reconcile the original operation")
    );
    for marker in [
        "retirement_archive_admitted_sha256",
        "retirement_archive_original_v1",
        "retirement_archive_restore_v1",
        "retirement_archive_restore_evidence_v1",
    ] {
        let mut orphan = ordinary.clone();
        orphan.insert(marker, mongodb::bson::Bson::Null);
        assert_eq!(
            pending(&orphan, |_, _, _| panic!("dangling marker must refuse")),
            Err(REFUSED),
            "{marker}",
        );
    }
    assert_eq!(
        pending(
            &doc! {"record": {"lifecycle": {"retirement_archive": Bson::Null}}},
            |_, _, _| panic!("a null gate has no source proof")
        ),
        Ok(false),
    );
    assert_eq!(
        pending(&doc! {"record": {}}, |_, _, _| panic!(
            "missing lifecycle must refuse"
        )),
        Err(REFUSED),
    );
    let held = doc! {"record":{"lifecycle":{"retirement_archive":{
        "format":1_i32,
        "operation_id":"00000000-0000-4000-8000-000000000001",
        "plan_sha256":"a".repeat(64),
        "source_sha256":"b".repeat(64),
        "exclusion_sha256":"c".repeat(64),
        "verified":null,
    }}}};
    assert_eq!(
        pending(&held, |_, _, _| panic!("missing receipt must hold")),
        Ok(true)
    );
    assert_eq!(
        commit_plan::<u64>(CommitObservation::Acknowledged),
        CommitPlan::Committed
    );
    assert_eq!(
        commit_plan::<u64>(CommitObservation::Rejected),
        CommitPlan::NotCommitted
    );
    assert_eq!(
        commit_plan::<u64>(CommitObservation::Ambiguous(None)),
        CommitPlan::Unknown
    );
    assert_eq!(
        commit_plan(CommitObservation::Ambiguous(Some(48))),
        CommitPlan::ReadSnapshotAt(48)
    );
}

#[test]
fn archive_release_requires_source_and_the_exact_verification_receipt() {
    let operation = "00000000-0000-4000-8000-000000000001";
    let request = serde_json::to_vec(&serde_json::json!({
        "format":1, "operation_id":operation, "sandbox_id":"s_archive", "expected_revision":5,
        "source_sha256":"a".repeat(64), "retirement_intent_sha256":"b".repeat(64),
        "home_identity":"home-a", "cohort_sha256":"c".repeat(64), "epoch":1, "roots":[],
        "exclusion_receipt":"/archive-fixture/preflight", "exclusion_sha256":"d".repeat(64),
    }))
    .unwrap();
    let manifest = ObjectReceipt {
        key: "fixture-manifest".into(),
        generation: "generation-1".into(),
        sha256: "e".repeat(64),
        bytes: 17,
    };
    let custody_sha256 = "a".repeat(64);
    let verification = serde_json::to_vec(&serde_json::json!({
        "format":1, "operation_id":operation, "manifest":manifest,
        "custody_sha256":custody_sha256, "restore_sha256":"f".repeat(64),
        "objects":1, "files":1, "documents":1, "bytes":17,
    }))
    .unwrap();
    let restore = ObjectReceipt {
        key: "fixture-restore".into(),
        generation: "generation-2".into(),
        sha256: digest(&verification),
        bytes: verification.len() as u64,
    };
    let row = doc! {
        "_id":"s_archive",
        "record":{"lifecycle":{"retirement_archive":{
            "format":1_i32, "operation_id":operation, "plan_sha256":"b".repeat(64),
            "source_sha256":"a".repeat(64), "exclusion_sha256":"d".repeat(64),
            "verified":{
                "manifest_sha256":&manifest.sha256,
                "custody_sha256":&custody_sha256,
                "verification_sha256":&restore.sha256,
            }
        }}},
        "retirement_archive_original_v1":{
            "request":Binary { subtype: BinarySubtype::Generic, bytes: request.clone() }
        },
        "retirement_archive_manifest_v1":mongodb::bson::serialize_to_bson(&manifest).unwrap(),
        "retirement_archive_restore_v1":mongodb::bson::serialize_to_bson(&restore).unwrap(),
        "retirement_archive_restore_evidence_v1":Binary {
            subtype: BinarySubtype::Generic, bytes: verification,
        },
    };
    assert_eq!(
        pending(&row, |source, decoded, bytes| {
            assert_eq!(source.get_str("_id").unwrap(), "s_archive");
            assert_eq!(decoded.operation_id, operation);
            assert_eq!(bytes, request.as_slice());
            Ok(())
        }),
        Ok(false)
    );

    for (field, value) in [
        ("key", Bson::from("other-key")),
        ("generation", Bson::from("other-generation")),
        ("sha256", Bson::from("0".repeat(64))),
        ("bytes", Bson::from(18_i64)),
    ] {
        let mut changed = row.clone();
        changed
            .get_document_mut("retirement_archive_manifest_v1")
            .unwrap()
            .insert(field, value);
        assert_eq!(pending(&changed, |_, _, _| Ok(())), Err(REFUSED), "{field}");
    }

    let mut missing = row;
    missing.remove("retirement_archive_restore_evidence_v1");
    assert_eq!(
        pending(&missing, |_, _, _| Err("source proof refused")),
        Err("source proof refused")
    );
    assert_eq!(
        pending(&missing, |_, _, _| Ok(())),
        Err("retirement archive command refused or incomplete; reconcile the original operation")
    );
}

#[test]
fn historical_inventory_requires_empty_rows_for_later_collections() {
    let previous = ["activity", "agent_log"];
    let new_collection = DatabaseRecord {
        collection: "agent_log_heads".into(),
        documents: 0,
        bytes: 0,
        sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
        objects: Vec::new(),
    };
    assert!(compatible_historical_record(&previous, &new_collection));

    let mut wrong = new_collection.clone();
    wrong.documents = 1;
    assert!(!compatible_historical_record(&previous, &wrong));
    wrong = new_collection.clone();
    wrong.bytes = 1;
    assert!(!compatible_historical_record(&previous, &wrong));
    wrong = new_collection.clone();
    wrong.sha256 = "0".repeat(64);
    assert!(!compatible_historical_record(&previous, &wrong));
    wrong = new_collection;
    wrong.objects.push(ObjectReceipt {
        key: "fixture-object".into(),
        generation: "generation-1".into(),
        sha256: "a".repeat(64),
        bytes: 1,
    });
    assert!(!compatible_historical_record(&previous, &wrong));
    wrong.collection = "agent_log".into();
    assert!(compatible_historical_record(&previous, &wrong));
}

#[test]
fn archive_manifest_preserves_wire_field_names_and_order() {
    let fixture = concat!(
        r#"{"format":1,"operation_id":"operation-1","request_sha256":"request","original_request":{"#,
        r#""key":"request","generation":"1","sha256":"request","bytes":1},"original_source":{"#,
        r#""key":"source","generation":"1","sha256":"source","bytes":2},"exclusion":{"#,
        r#""key":"exclusion","generation":"1","sha256":"exclusion","bytes":3},"custody":{"#,
        r#""format":1,"bucket":"fixture","metageneration":"1","permanent_hold":true,"#,
        r#""private_uniform_access":true,"independent_read_only":true},"schema_sha256":"schema","#,
        r#""external":[],"files":[],"database":[]}"#,
    );
    let manifest: Manifest = serde_json::from_str(fixture).unwrap();
    assert!(manifest.external_objects.is_empty());
    assert_eq!(serde_json::to_string(&manifest).unwrap(), fixture);
}

#[test]
fn quarantine_peaks_track_guard_lifetimes_only_when_enabled() {
    let ordinary = Arc::new(QuarantineMetrics::default());
    let guard = CleanupTaskGuard::new(Arc::clone(&ordinary));
    assert_eq!(ordinary.active_cleanup_tasks.load(Ordering::SeqCst), 1);
    assert_eq!(ordinary.peak_cleanup_tasks(), None);
    drop(guard);
    assert_eq!(ordinary.active_cleanup_tasks.load(Ordering::SeqCst), 0);

    let tracked = Arc::new(QuarantineMetrics::tracking_peaks());
    let first = CleanupTaskGuard::new(Arc::clone(&tracked));
    {
        let _second = CleanupTaskGuard::new(Arc::clone(&tracked));
        assert_eq!(tracked.active_cleanup_tasks.load(Ordering::SeqCst), 2);
    }
    drop(first);
    assert_eq!(tracked.active_cleanup_tasks.load(Ordering::SeqCst), 0);
    assert_eq!(tracked.peak_cleanup_tasks(), Some(2));
}

#[test]
fn admission_backoff_caps_without_wrapping_the_attempt() {
    let cases = [
        (1, 0, 5),
        (2, 0, 10),
        (3, 0, 20),
        (4, 0, 40),
        (5, 0, 80),
        (64, 18, 98),
        (u32::MAX, u64::MAX, 111),
    ];
    for (attempt, seed, millis) in cases {
        assert_eq!(admission_delay(attempt, seed), millis);
    }
}

#[tokio::test(start_paused = true)]
async fn admission_backoff_does_not_wait_on_first_attempt_or_past_deadline() {
    let started = tokio::time::Instant::now();
    let mut retry = AdmissionRetries::new();
    assert!(retry.next().await);
    assert_eq!(tokio::time::Instant::now(), started);

    tokio::time::advance(Duration::from_millis(4_999)).await;
    assert!(!retry.next().await);
    assert_eq!(
        tokio::time::Instant::now(),
        started + Duration::from_secs(5)
    );
    assert!(!retry.next().await);
}

#[tokio::test(start_paused = true)]
async fn cancelling_admission_sleep_keeps_the_original_deadline() {
    let started = tokio::time::Instant::now();
    let mut retry = AdmissionRetries::new();
    assert!(retry.next().await);

    tokio::time::advance(Duration::from_millis(4_998)).await;
    {
        let mut waiting = Box::pin(retry.next());
        assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    }
    assert_eq!(
        tokio::time::Instant::now(),
        started + Duration::from_millis(4_998)
    );

    assert!(!retry.next().await);
    assert_eq!(
        tokio::time::Instant::now(),
        started + Duration::from_secs(5)
    );
    assert!(!retry.next().await);
}

#[tokio::test]
async fn transaction_page_reports_exact_limits_and_driver_errors() {
    for limit in [0, 257] {
        let error = transaction_page::validate_limit(limit).unwrap_err();
        assert_eq!(
            error.get_custom::<&str>().copied(),
            Some("transaction page limit must be 1..=256")
        );
    }
    assert!(transaction_page::validate_limit(1).is_ok());
    assert!(transaction_page::validate_limit(256).is_ok());
    let rows = [doc! {"_id":"b"}, doc! {"_id":"a"}];
    assert_eq!(
        transaction_page::collect(stream::iter(rows.clone().map(Ok)), 2)
            .await
            .unwrap(),
        rows
    );
    let refusal = mongodb::error::Error::custom("fixture read failed");
    let source = stream::iter([Ok(Document::new()), Err(refusal)]);
    let error = transaction_page::collect(source, 1).await.unwrap_err();
    assert_eq!(
        error.get_custom::<&str>().copied(),
        Some("fixture read failed")
    );
}

#[path = "boundary/agent_log_output_evidence.rs"]
mod agent_log_output_evidence;
#[path = "boundary/control_receipt.rs"]
mod control_receipt;
#[path = "boundary/retained_decisions.rs"]
mod retained_decisions;

#[path = "boundary/agent_access_requests.rs"]
mod agent_access_requests;
#[path = "boundary/workspace_worker_store.rs"]
mod workspace_worker_store;

#[path = "boundary/cleanup_admission.rs"]
mod cleanup_admission;

#[path = "boundary/legacy_receipts.rs"]
mod legacy_receipts;

#[path = "boundary/pause_publication.rs"]
mod pause_publication;
#[path = "boundary/pause_store_intake.rs"]
mod pause_store_intake;
#[path = "boundary/pause_suspend_source.rs"]
mod pause_suspend_source;

#[path = "boundary/conversation_interrupt_timing.rs"]
mod conversation_interrupt_timing;
#[path = "boundary/retained_revive_readback.rs"]
mod retained_revive_readback;

#[path = "boundary/conversation_terminal_text.rs"]
mod conversation_terminal_text;

#[path = "boundary/conversation_capacity_prefix.rs"]
mod conversation_capacity_prefix;

#[path = "boundary/conversation_pending_approvals.rs"]
mod conversation_pending_approvals;

#[path = "boundary/settled_rollback.rs"]
mod settled_rollback;

#[path = "boundary/settled_rollback_finality.rs"]
mod settled_rollback_finality;

#[path = "boundary/worktrees.rs"]
mod worktrees;

#[path = "boundary/create_rollback.rs"]
mod create_rollback;

#[path = "boundary/agent_log_evidence.rs"]
mod agent_log_evidence;

#[path = "boundary/agent_log_adoption_pressure.rs"]
mod agent_log_adoption_pressure;

#[path = "boundary/conversation_receipt_replay.rs"]
mod conversation_receipt_replay;

#[path = "boundary/legacy_sandbox.rs"]
mod legacy_sandbox;

#[path = "boundary/title_mutation.rs"]
mod title_mutation;

#[path = "boundary/legacy_reuse_lifecycle.rs"]
mod legacy_reuse_lifecycle;

#[path = "boundary/segment_response.rs"]
mod segment_response;

#[path = "boundary/segment_response_boundary.rs"]
mod segment_response_boundary;

#[path = "boundary/segment_response_window.rs"]
mod segment_response_window;

#[path = "boundary/segment_response_advance.rs"]
mod segment_response_advance;

#[path = "boundary/segment_response_reader.rs"]
mod segment_response_reader;

#[path = "boundary/segment_response_suffix.rs"]
mod segment_response_suffix;

#[path = "boundary/segment_output_page.rs"]
mod segment_output_page;

#[path = "boundary/checkpoint_storage.rs"]
mod checkpoint_storage;

#[path = "boundary/conversation_checkpoint_storage.rs"]
mod conversation_checkpoint_storage;

#[path = "boundary/reconciliation_park.rs"]
mod reconciliation_park;

#[path = "boundary/conversation_reopen_fence.rs"]
mod conversation_reopen_fence;

#[path = "boundary/segment_indexed_capture.rs"]
mod segment_indexed_capture;

#[path = "boundary/segment_indexed_turn.rs"]
mod segment_indexed_turn;

#[path = "boundary/segment_source_points.rs"]
mod segment_source_points;

#[path = "boundary/agent_reuse.rs"]
mod agent_reuse;
#[path = "boundary/agent_reuse_history.rs"]
mod agent_reuse_history;
#[path = "boundary/agent_reuse_publication.rs"]
mod agent_reuse_publication;
#[path = "boundary/agent_roster.rs"]
mod agent_roster;
#[path = "boundary/agent_titles.rs"]
mod agent_titles;
#[path = "boundary/title_evidence.rs"]
mod title_evidence;

#[path = "boundary/workspace_scoped_evidence.rs"]
mod workspace_scoped_evidence;

#[path = "boundary/writer_capacity.rs"]
mod writer_capacity;

#[path = "boundary/writer_rollover.rs"]
mod writer_rollover;

#[path = "boundary/writer_encoding.rs"]
mod writer_encoding;

#[path = "boundary/writer_head.rs"]
mod writer_head;

#[path = "boundary/writer_preflight.rs"]
mod writer_preflight;

#[path = "boundary/writer_seal.rs"]
mod writer_seal;

#[path = "boundary/writer_batch.rs"]
mod writer_batch;

#[path = "boundary/stop_settlement.rs"]
mod stop_settlement;
#[path = "boundary/stop_settlement_query.rs"]
mod stop_settlement_query;

#[path = "boundary/control_publication_error.rs"]
mod control_publication_error;

#[path = "boundary/writer_link.rs"]
mod writer_link;

#[path = "boundary/writer_projection_custody.rs"]
mod writer_projection_custody;

#[path = "boundary/maintenance_reconciliation.rs"]
mod maintenance_reconciliation;

#[path = "boundary/inactivity_activity.rs"]
mod inactivity_activity;

#[path = "boundary/inactivity_certification.rs"]
mod inactivity_certification;

#[path = "boundary/inactivity_log_budget.rs"]
mod inactivity_log_budget;

#[path = "boundary/inactivity_precheck.rs"]
mod inactivity_precheck;

#[path = "boundary/reopen_history.rs"]
mod reopen_history;

#[path = "boundary/reopen_receipt.rs"]
mod reopen_receipt;

#[path = "boundary/retirement_child_fence.rs"]
mod retirement_child_fence;

#[path = "boundary/retirement_receipt.rs"]
mod retirement_receipt;

#[path = "boundary/command_review_projection.rs"]
mod command_review_projection;

#[path = "boundary/delete_publication.rs"]
mod delete_publication;

#[path = "boundary/account_fence.rs"]
mod account_fence;

#[path = "boundary/capacity_recovery_format2.rs"]
mod capacity_recovery_format2;

#[path = "boundary/writer_projection_limits.rs"]
mod writer_projection_limits;

#[path = "boundary/writer_evidence_header.rs"]
mod writer_evidence_header;

#[path = "boundary/writer_evidence_record.rs"]
mod writer_evidence_record;

#[path = "boundary/settlement_readback.rs"]
mod settlement_readback;

#[path = "boundary/restart_ready_custody.rs"]
mod restart_ready_custody;

#[path = "boundary/writer_evidence_key.rs"]
mod writer_evidence_key;

#[path = "boundary/startup_open_rules.rs"]
mod startup_open_rules;

#[path = "boundary/startup_open_codec.rs"]
mod startup_open_codec;

#[path = "boundary/writer_projection_rows.rs"]
mod writer_projection_rows;

#[path = "boundary/preview_budget.rs"]
mod preview_budget;

#[path = "boundary/numbered_phase.rs"]
mod numbered_phase;

#[path = "boundary/operation_readback.rs"]
mod operation_readback;

#[path = "boundary/channel_reuse.rs"]
mod channel_reuse;

#[path = "boundary/cold_receiver.rs"]
mod cold_receiver;
#[path = "boundary/create_allocation_dispatch.rs"]
mod create_allocation_dispatch;
#[path = "boundary/home_dispatch.rs"]
mod home_dispatch;
#[path = "boundary/rollback_home.rs"]
mod rollback_home;

#[path = "boundary/active_certificate_rules.rs"]
mod active_certificate_rules;

#[path = "boundary/active_certificate_successor.rs"]
mod active_certificate_successor;

#[path = "boundary/active_certificate_write.rs"]
mod active_certificate_write;

#[path = "boundary/retirement_archive_census.rs"]
mod retirement_archive_census;

#[path = "boundary/command_ledger_rules.rs"]
mod command_ledger_rules;
#[path = "boundary/command_row_authority.rs"]
mod command_row_authority;

#[path = "boundary/active_certificate_frame.rs"]
mod active_certificate_frame;

#[path = "boundary/active_certificate_readback.rs"]
mod active_certificate_readback;

#[path = "boundary/active_certificate_prepare.rs"]
mod active_certificate_prepare;

#[path = "boundary/lane_settlement.rs"]
mod lane_settlement;

#[tokio::test]
async fn isolated_epoch_rotation_requires_live_owned_epoch() {
    use cma_core_store::transaction_terminal::isolated_pool::IsolatedClientPool;
    use mongodb::{options::ClientOptions, Client};

    let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    let fallback = IsolatedClientPool::fallback(Client::with_options(options.clone()).unwrap());
    let shared = fallback.checkout().unwrap();
    assert!(!shared.owns_client());
    assert!(!fallback.retire_epoch(&shared));
    assert_eq!(fallback.current_epoch(), Some(1));
    assert_eq!(fallback.rotations(), 0);

    let isolated = IsolatedClientPool::from_options(options);
    let first = isolated.checkout().unwrap();
    assert!(first.owns_client());
    assert_eq!(first.epoch(), 1);
    assert!(isolated.retire_epoch(&first));
    assert_eq!(isolated.current_epoch(), Some(2));
    assert_eq!(isolated.rotations(), 1);
    assert!(!isolated.retire_epoch(&first));
    assert_eq!(isolated.current_epoch(), Some(2));
    assert_eq!(isolated.rotations(), 1);
    let second = isolated.checkout().unwrap();
    assert_eq!(second.epoch(), 2);
    assert!(isolated.retire_epoch(&second));
    assert_eq!(isolated.current_epoch(), Some(3));
    assert_eq!(isolated.rotations(), 2);
}

#[test]
fn retired_queue_uses_exact_capacity_and_worker_custody() {
    use cma_core_store::transaction_terminal::isolated_pool_rules::retired_queue_plan;

    let idle_below_capacity = retired_queue_plan(127, false);
    assert!(!idle_below_capacity.evict_oldest);
    assert!(idle_below_capacity.start_worker);
    let busy_at_capacity = retired_queue_plan(128, true);
    assert!(busy_at_capacity.evict_oldest);
    assert!(!busy_at_capacity.start_worker);
    let idle_above_capacity = retired_queue_plan(129, false);
    assert!(idle_above_capacity.evict_oldest);
    assert!(idle_above_capacity.start_worker);
}

#[test]
fn retired_client_handoff_requires_all_three_conditions() {
    use cma_core_store::transaction_terminal::isolated_pool_rules::handoff_retired_client;

    assert!(handoff_retired_client(Some(true), true));
    assert!(!handoff_retired_client(None, true));
    assert!(!handoff_retired_client(Some(false), true));
    assert!(!handoff_retired_client(Some(true), false));
}

#[test]
fn isolated_checkout_uses_the_current_epoch_or_exact_successor() {
    use cma_core_store::transaction_terminal::isolated_pool_rules::checkout_plan;

    assert!(matches!(checkout_plan(Some(17), 11), Ok(17)));
    for (next, successor) in [(11, 12), (u64::MAX, u64::MAX)] {
        let Err(plan) = checkout_plan(None::<u64>, next) else {
            panic!("an empty pool must build a client");
        };
        assert_eq!(plan.replacement, next);
        assert_eq!(plan.next, successor);
    }
}

#[tokio::test]
async fn isolated_pool_initial_state_follows_runtime_and_factory() {
    use cma_core_store::transaction_terminal::isolated_pool::IsolatedClientPool;
    use mongodb::{error::ErrorKind, options::ClientOptions, Client};

    let options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    let ready = IsolatedClientPool::from_options(options.clone());
    assert_eq!(ready.current_epoch(), Some(1));
    let first = ready.checkout().unwrap();
    assert!(first.owns_client());
    assert_eq!(first.epoch(), 1);
    assert!(ready.retire_epoch(&first));
    assert_eq!(ready.current_epoch(), Some(2));

    let outside_options = options.clone();
    let deferred = std::thread::spawn(move || IsolatedClientPool::from_options(outside_options))
        .join()
        .unwrap();
    assert!(deferred.uses_isolated_clients());
    assert_eq!(deferred.current_epoch(), None);
    assert_eq!(deferred.checkout().unwrap().epoch(), 1);

    let mut invalid = options.clone();
    invalid.max_pool_size = Some(0);
    let refused = IsolatedClientPool::from_options(invalid);
    assert!(refused.uses_isolated_clients());
    assert_eq!(refused.current_epoch(), None);
    let error = refused.checkout().err().unwrap();
    assert!(
        matches!(*error.kind, ErrorKind::InvalidArgument { ref message, .. }
            if message == "cannot specify maxPoolSize=0")
    );
    assert_eq!(refused.current_epoch(), None);

    let borrowed = IsolatedClientPool::fallback(Client::with_options(options).unwrap());
    assert!(!borrowed.uses_isolated_clients());
    assert_eq!(borrowed.current_epoch(), None);
    let first = borrowed.checkout().unwrap();
    assert!(!first.owns_client());
    assert_eq!(first.epoch(), 1);
}

#[path = "boundary/agent_log_codec_key.rs"]
mod agent_log_codec_key;

#[path = "boundary/operation_claims.rs"]
mod operation_claims;

#[path = "boundary/agent_log_codec_turn.rs"]
mod agent_log_codec_turn;

#[path = "boundary/agent_log_codec_historical.rs"]
mod agent_log_codec_historical;

#[path = "boundary/agent_log_projection_identity.rs"]
mod agent_log_projection_identity;

#[path = "boundary/agent_log_projection_point.rs"]
mod agent_log_projection_point;

#[test]
fn isolated_epoch_build_preserves_the_selected_source() {
    use cma_core_store::transaction_terminal::isolated_pool_rules::{
        epoch_build_source, ClientSource,
    };

    let isolated = ClientSource::<String, String>::Isolated("factory".into());
    let ClientSource::Isolated((factory, epoch)) = epoch_build_source(&isolated, 41) else {
        panic!("an isolated source must use its factory");
    };
    assert_eq!(epoch, 41);
    let ClientSource::Isolated(original_factory) = &isolated else {
        panic!("the test source is isolated");
    };
    assert!(std::ptr::eq(factory, original_factory));

    let fallback = ClientSource::<String, String>::Fallback("borrowed".into());
    let ClientSource::Fallback((client, epoch)) = epoch_build_source(&fallback, u64::MAX) else {
        panic!("a fallback source must borrow its client");
    };
    assert_eq!(epoch, u64::MAX);
    let ClientSource::Fallback(original_client) = &fallback else {
        panic!("the test source is a fallback");
    };
    assert!(std::ptr::eq(client, original_client));
}

#[path = "boundary/agent_log_creation_metadata.rs"]
mod agent_log_creation_metadata;

#[path = "boundary/agent_log_seal_metadata.rs"]
mod agent_log_seal_metadata;

#[path = "boundary/agent_log_metadata_point.rs"]
mod agent_log_metadata_point;

#[test]
fn isolated_epoch_record_keeps_client_and_reaper_custody() {
    use cma_core_store::transaction_terminal::isolated_pool_rules::{epoch_record, ClientSource};

    let owned = epoch_record(41, ClientSource::Isolated(("new client", "reaper")));
    assert_eq!(owned.epoch, 41);
    assert_eq!(owned.client, "new client");
    assert!(owned.owns_client);
    assert_eq!(owned.reaper, Some("reaper"));
    assert!(!owned.retired);

    let borrowed = epoch_record::<_, &str>(42, ClientSource::Fallback("shared client"));
    assert_eq!(borrowed.epoch, 42);
    assert_eq!(borrowed.client, "shared client");
    assert!(!borrowed.owns_client);
    assert_eq!(borrowed.reaper, None);
    assert!(!borrowed.retired);
}

#[path = "boundary/agent_log_head_metadata.rs"]
mod agent_log_head_metadata;
#[path = "boundary/mongo_peer.rs"]
mod mongo_peer;
#[path = "boundary/scripted_peer.rs"]
mod scripted_peer;

#[path = "boundary/admission_retry.rs"]
mod admission_retry;
#[path = "boundary/agent_log_event_views.rs"]
mod agent_log_event_views;
#[path = "boundary/agent_log_handles.rs"]
mod agent_log_handles;
#[path = "boundary/agent_log_segment_source.rs"]
mod agent_log_segment_source;
#[path = "boundary/isolated_sessions.rs"]
mod isolated_sessions;

#[path = "boundary/agent_log_segment_range.rs"]
mod agent_log_segment_range;

#[path = "boundary/recovery_result.rs"]
mod recovery_result;

#[path = "boundary/recovery_current_result.rs"]
mod recovery_current_result;

#[path = "boundary/recovery_receipt_binding.rs"]
mod recovery_receipt_binding;

#[path = "boundary/agent_log_segment_scan.rs"]
mod agent_log_segment_scan;
#[path = "boundary/agent_worker_capacity.rs"]
mod agent_worker_capacity;

#[path = "boundary/agent_log_scan_telemetry.rs"]
mod agent_log_scan_telemetry;

#[path = "boundary/ledger_collection_progress.rs"]
mod ledger_collection_progress;

#[path = "boundary/capacity_source_receipt.rs"]
mod capacity_source_receipt;
#[path = "boundary/connection_recovery_activity.rs"]
mod connection_recovery_activity;

#[path = "boundary/recovery_receipt_read.rs"]
mod recovery_receipt_read;
#[path = "boundary/recovery_worker.rs"]
mod recovery_worker;

#[path = "boundary/agent_log_segment_routing.rs"]
mod agent_log_segment_routing;

#[path = "boundary/recovery_carrier_replace.rs"]
mod recovery_carrier_replace;

#[path = "boundary/agent_log_capture_points.rs"]
mod agent_log_capture_points;

#[path = "boundary/recovery_carrier_envelope.rs"]
mod recovery_carrier_envelope;

#[path = "boundary/recovery_original_open.rs"]
mod recovery_original_open;

#[path = "boundary/recovery_carrier_scalars.rs"]
mod recovery_carrier_scalars;

#[path = "boundary/recovery_carrier_fields.rs"]
mod recovery_carrier_fields;

#[path = "boundary/agent_log_capture_tail.rs"]
mod agent_log_capture_tail;

#[path = "boundary/recovery_carrier_discriminators.rs"]
mod recovery_carrier_discriminators;

#[path = "boundary/agent_log_transcript_points.rs"]
mod agent_log_transcript_points;

#[path = "boundary/recovery_carrier_nullable.rs"]
mod recovery_carrier_nullable;

#[path = "boundary/agent_log_transcript_messages.rs"]
mod agent_log_transcript_messages;

#[path = "boundary/agent_log_transcript_header.rs"]
mod agent_log_transcript_header;

#[path = "boundary/recovery_carrier_shape.rs"]
mod recovery_carrier_shape;

#[path = "boundary/recorded_publication.rs"]
mod recorded_publication;
#[path = "boundary/recovery_accepted_authority.rs"]
mod recovery_accepted_authority;
#[path = "boundary/recovery_admission.rs"]
mod recovery_admission;
#[path = "boundary/recovery_authority.rs"]
mod recovery_authority;
#[path = "boundary/recovery_carrier_fixture.rs"]
mod recovery_carrier_fixture;
#[path = "boundary/recovery_receipts.rs"]
mod recovery_receipts;
#[path = "boundary/recovery_settlement.rs"]
mod recovery_settlement;
#[path = "boundary/recovery_source.rs"]
mod recovery_source;
#[path = "boundary/recovery_status.rs"]
mod recovery_status;
#[path = "boundary/recovery_transactions.rs"]
mod recovery_transactions;

#[path = "boundary/recovery_carrier.rs"]
mod recovery_carrier;

#[path = "boundary/recovery_carrier_store.rs"]
mod recovery_carrier_store;

#[path = "boundary/recovery_children.rs"]
mod recovery_children;

#[path = "boundary/recovery_carrier_key.rs"]
mod recovery_carrier_key;

#[path = "boundary/agent_log_capture_legacy.rs"]
mod agent_log_capture_legacy;

#[path = "boundary/recovery_settlement_quota.rs"]
mod recovery_settlement_quota;

#[path = "boundary/recovery_settlement_claim.rs"]
mod recovery_settlement_claim;

#[path = "boundary/agent_log_legacy_preview.rs"]
mod agent_log_legacy_preview;

#[path = "boundary/recovery_accepted_owner.rs"]
mod recovery_accepted_owner;

#[path = "boundary/recovery_parent_fence.rs"]
mod recovery_parent_fence;

#[path = "boundary/recovery_policy_fence.rs"]
mod recovery_policy_fence;

#[path = "boundary/agent_log_publication_record.rs"]
mod agent_log_publication_record;

#[path = "boundary/recovery_lineage_bounds.rs"]
mod recovery_lineage_bounds;

#[path = "boundary/recovery_admission_source.rs"]
mod recovery_admission_source;

#[path = "boundary/recovery_restart.rs"]
mod recovery_restart;
#[path = "boundary/recovery_restart_route.rs"]
mod recovery_restart_route;

#[path = "boundary/recovery_checkpoint_source.rs"]
mod recovery_checkpoint_source;

#[path = "boundary/recovery_agent_fence.rs"]
mod recovery_agent_fence;

#[path = "boundary/receiver_incarnation_readback.rs"]
mod receiver_incarnation_readback;

#[path = "boundary/agent_log_abort_order.rs"]
mod agent_log_abort_order;
#[path = "boundary/agent_log_adoption.rs"]
mod agent_log_adoption;
#[path = "boundary/agent_log_append.rs"]
mod agent_log_append;
#[path = "boundary/agent_log_appended_event.rs"]
mod agent_log_appended_event;
#[path = "boundary/agent_log_audit_command.rs"]
mod agent_log_audit_command;
#[path = "boundary/agent_log_audit_unit.rs"]
mod agent_log_audit_unit;
#[path = "boundary/agent_log_capture.rs"]
mod agent_log_capture;
#[path = "boundary/agent_log_checkpoint.rs"]
mod agent_log_checkpoint;
#[path = "boundary/agent_log_command_evidence.rs"]
mod agent_log_command_evidence;
#[path = "boundary/agent_log_conversation.rs"]
mod agent_log_conversation;
#[path = "boundary/agent_log_gate_command.rs"]
mod agent_log_gate_command;
#[path = "boundary/agent_log_keyed_append.rs"]
mod agent_log_keyed_append;
#[path = "boundary/agent_log_keyed_publication.rs"]
mod agent_log_keyed_publication;
#[path = "boundary/agent_log_legacy_append.rs"]
mod agent_log_legacy_append;
#[path = "boundary/agent_log_legacy_audit.rs"]
mod agent_log_legacy_audit;
#[path = "boundary/agent_log_legacy_proof.rs"]
mod agent_log_legacy_proof;
#[path = "boundary/agent_log_legacy_transcript.rs"]
mod agent_log_legacy_transcript;
#[path = "boundary/agent_log_ordinary.rs"]
mod agent_log_ordinary;
#[path = "boundary/agent_log_refusals.rs"]
mod agent_log_refusals;
#[path = "boundary/agent_log_retirement.rs"]
mod agent_log_retirement;
#[path = "boundary/agent_log_segment_readback.rs"]
mod agent_log_segment_readback;
#[path = "boundary/agent_log_segment_reads.rs"]
mod agent_log_segment_reads;
#[path = "boundary/agent_log_segment_schema.rs"]
mod agent_log_segment_schema;
#[path = "boundary/agent_log_store.rs"]
mod agent_log_store;
#[path = "boundary/agent_log_terminal.rs"]
mod agent_log_terminal;
#[path = "boundary/agent_log_window.rs"]
mod agent_log_window;
#[path = "boundary/agent_log_writer_commit.rs"]
mod agent_log_writer_commit;
#[path = "boundary/legacy_prefix_admission.rs"]
mod legacy_prefix_admission;

#[path = "boundary/task_audit.rs"]
mod task_audit;

#[path = "boundary/recovery_commit_result.rs"]
mod recovery_commit_result;

#[path = "boundary/recovery_status_projection.rs"]
mod recovery_status_projection;

#[path = "boundary/desktop_lease_evidence.rs"]
mod desktop_lease_evidence;

#[path = "boundary/recovery_lineage_cursor.rs"]
mod recovery_lineage_cursor;

#[path = "boundary/agent_tool_open_fence.rs"]
mod agent_tool_open_fence;

#[path = "boundary/create_terminal_custody.rs"]
mod create_terminal_custody;

#[path = "boundary/checkpoint_part_layout.rs"]
mod checkpoint_part_layout;

#[path = "boundary/agent_tool_open_identity.rs"]
mod agent_tool_open_identity;

#[path = "boundary/suggestions.rs"]
mod suggestions;

#[path = "boundary/observation_acquisition.rs"]
mod observation_acquisition;
#[path = "boundary/observation_reads.rs"]
mod observation_reads;
#[path = "boundary/open_reply_loss.rs"]
mod open_reply_loss;

#[path = "boundary/legacy_history.rs"]
mod legacy_history;

#[path = "boundary/work_lease_renewal.rs"]
mod work_lease_renewal;

#[path = "boundary/active_receiver.rs"]
mod active_receiver;
#[path = "boundary/active_receiver_renewal.rs"]
mod active_receiver_renewal;
#[path = "boundary/owner_hierarchy.rs"]
mod owner_hierarchy;
#[path = "boundary/played_server.rs"]
mod played_server;
#[path = "boundary/sandbox_summary_projection.rs"]
mod sandbox_summary_projection;
#[path = "boundary/sealed_retirement_discovery.rs"]
mod sealed_retirement_discovery;
#[path = "boundary/snapshot_agent_projection.rs"]
mod snapshot_agent_projection;
#[path = "boundary/snapshot_batch_page.rs"]
mod snapshot_batch_page;
#[path = "boundary/snapshot_batched_children.rs"]
mod snapshot_batched_children;
#[path = "boundary/snapshot_hierarchy.rs"]
mod snapshot_hierarchy;
#[path = "boundary/snapshot_sandbox_read.rs"]
mod snapshot_sandbox_read;
#[path = "boundary/stale_turn_evidence.rs"]
mod stale_turn_evidence;
#[path = "boundary/stale_turn_settlement.rs"]
mod stale_turn_settlement;
#[path = "boundary/work_claim.rs"]
mod work_claim;
#[path = "boundary/work_claim_authority.rs"]
mod work_claim_authority;
#[path = "boundary/work_envelope.rs"]
mod work_envelope;
#[path = "boundary/work_lease_parent.rs"]
mod work_lease_parent;
#[path = "boundary/work_lease_update.rs"]
mod work_lease_update;
#[path = "boundary/work_publication.rs"]
mod work_publication;
#[path = "boundary/workspace_admission.rs"]
mod workspace_admission;
#[path = "boundary/workspace_admission_retry.rs"]
mod workspace_admission_retry;
#[path = "boundary/workspace_directory_tombstones.rs"]
mod workspace_directory_tombstones;
#[path = "boundary/workspace_due_page.rs"]
mod workspace_due_page;
#[path = "boundary/workspace_effect_target.rs"]
mod workspace_effect_target;
#[path = "boundary/workspace_numbered_renewal.rs"]
mod workspace_numbered_renewal;
#[path = "boundary/workspace_operation_custody.rs"]
mod workspace_operation_custody;
#[path = "boundary/workspace_orphan_deferral.rs"]
mod workspace_orphan_deferral;
#[path = "boundary/workspace_prepare_recovery.rs"]
mod workspace_prepare_recovery;
#[path = "boundary/workspace_publication_save.rs"]
mod workspace_publication_save;
#[path = "boundary/workspace_removal_admission.rs"]
mod workspace_removal_admission;
#[path = "boundary/workspace_removal_cascade.rs"]
mod workspace_removal_cascade;
#[path = "boundary/workspace_removal_child_finality.rs"]
mod workspace_removal_child_finality;
#[path = "boundary/workspace_removal_children.rs"]
mod workspace_removal_children;
#[path = "boundary/workspace_removal_preparation.rs"]
mod workspace_removal_preparation;
#[path = "boundary/workspace_revival.rs"]
mod workspace_revival;
#[path = "boundary/workspaces.rs"]
mod workspaces;
#[path = "boundary/writer_floor.rs"]
mod writer_floor;

#[path = "boundary/image_update_ingress.rs"]
mod image_update_ingress;

#[path = "boundary/admission_commit.rs"]
mod admission_commit;
#[path = "boundary/admission_names.rs"]
mod admission_names;
#[path = "boundary/admission_records.rs"]
mod admission_records;
#[path = "boundary/admission_replay.rs"]
mod admission_replay;
#[path = "boundary/adoption_prepared.rs"]
mod adoption_prepared;
#[path = "boundary/adoption_retirement.rs"]
mod adoption_retirement;
#[path = "boundary/adoption_selection.rs"]
mod adoption_selection;
#[path = "boundary/adoption_staging.rs"]
mod adoption_staging;
#[path = "boundary/adoption_store.rs"]
mod adoption_store;
#[path = "boundary/adoption_witness.rs"]
mod adoption_witness;
#[path = "boundary/agent_admission.rs"]
mod agent_admission;
#[path = "boundary/agent_admission_errors.rs"]
mod agent_admission_errors;
#[path = "boundary/agent_admission_integrity.rs"]
mod agent_admission_integrity;
#[path = "boundary/agent_admission_parent.rs"]
mod agent_admission_parent;
#[path = "boundary/agent_admission_parents.rs"]
mod agent_admission_parents;
#[path = "boundary/agent_admission_placement.rs"]
mod agent_admission_placement;
#[path = "boundary/agent_admission_replay_source.rs"]
mod agent_admission_replay_source;
#[path = "boundary/agent_connection_observations.rs"]
mod agent_connection_observations;
#[path = "boundary/agent_control_errors.rs"]
mod agent_control_errors;
#[path = "boundary/agent_displaced_lease.rs"]
mod agent_displaced_lease;
#[path = "boundary/agent_due_work.rs"]
mod agent_due_work;
#[path = "boundary/agent_inspection_park.rs"]
mod agent_inspection_park;
#[path = "boundary/agent_lifecycle_startup.rs"]
mod agent_lifecycle_startup;
#[path = "boundary/agent_log_bson_views.rs"]
mod agent_log_bson_views;
#[path = "boundary/agent_log_transaction_scope.rs"]
mod agent_log_transaction_scope;
#[path = "boundary/agent_observation_custody.rs"]
mod agent_observation_custody;
#[path = "boundary/agent_observation_lease.rs"]
mod agent_observation_lease;
#[path = "boundary/agent_observation_refresh_round.rs"]
mod agent_observation_refresh_round;
#[path = "boundary/agent_operation.rs"]
mod agent_operation;
#[path = "boundary/agent_output_generation.rs"]
mod agent_output_generation;
#[path = "boundary/agent_records.rs"]
mod agent_records;
#[path = "boundary/agent_task_activity.rs"]
mod agent_task_activity;
#[path = "boundary/agent_task_status.rs"]
mod agent_task_status;
#[path = "boundary/append_readback.rs"]
mod append_readback;
#[path = "boundary/attachment_witness.rs"]
mod attachment_witness;
#[path = "boundary/control_attempt.rs"]
mod control_attempt;
#[path = "boundary/control_lineage.rs"]
mod control_lineage;
#[path = "boundary/control_parents.rs"]
mod control_parents;
#[path = "boundary/control_preparation.rs"]
mod control_preparation;
#[path = "boundary/control_publication.rs"]
mod control_publication;
#[path = "boundary/control_records.rs"]
mod control_records;
#[path = "boundary/control_retry.rs"]
mod control_retry;
#[path = "boundary/control_retry_record.rs"]
mod control_retry_record;
#[path = "boundary/control_transaction.rs"]
mod control_transaction;
#[path = "boundary/creation_admission.rs"]
mod creation_admission;
#[path = "boundary/credit_check.rs"]
mod credit_check;
#[path = "boundary/delete_checkout_identity.rs"]
mod delete_checkout_identity;
#[path = "boundary/delete_finality_record.rs"]
mod delete_finality_record;
#[path = "boundary/delete_finality_shape.rs"]
mod delete_finality_shape;
#[path = "boundary/delete_offline_path.rs"]
mod delete_offline_path;
#[path = "boundary/delete_retained_startup.rs"]
mod delete_retained_startup;
#[path = "boundary/event_append.rs"]
mod event_append;
#[path = "boundary/event_reads.rs"]
mod event_reads;
#[path = "boundary/exclusive_sessions.rs"]
mod exclusive_sessions;
#[path = "boundary/failed_admission.rs"]
mod failed_admission;
#[path = "boundary/failure_pacing.rs"]
mod failure_pacing;
#[path = "boundary/history_log.rs"]
mod history_log;
#[path = "boundary/image_update_admission.rs"]
mod image_update_admission;
#[path = "boundary/image_update_permit.rs"]
mod image_update_permit;
#[path = "boundary/inspection_parking.rs"]
mod inspection_parking;
#[path = "boundary/inspection_settlement.rs"]
mod inspection_settlement;
#[path = "boundary/launch_repair_receipt.rs"]
mod launch_repair_receipt;
#[path = "boundary/legacy_sessions.rs"]
mod legacy_sessions;
#[path = "boundary/message_feedback.rs"]
mod message_feedback;
#[path = "boundary/owner_stop.rs"]
mod owner_stop;
#[path = "boundary/ownership_hold.rs"]
mod ownership_hold;
#[path = "boundary/pending_adoption.rs"]
mod pending_adoption;
#[path = "boundary/pending_interrupt_pickup.rs"]
mod pending_interrupt_pickup;
#[path = "boundary/publication_apply.rs"]
mod publication_apply;
#[path = "boundary/publication_contention.rs"]
mod publication_contention;
#[path = "boundary/publication_history.rs"]
mod publication_history;
#[path = "boundary/publication_log.rs"]
mod publication_log;
#[path = "boundary/publication_parents.rs"]
mod publication_parents;
#[path = "boundary/publication_receipt.rs"]
mod publication_receipt;
#[path = "boundary/publication_step.rs"]
mod publication_step;
#[path = "boundary/publication_write.rs"]
mod publication_write;
#[path = "boundary/receiver_pause.rs"]
mod receiver_pause;
#[path = "boundary/recovery_discovery.rs"]
mod recovery_discovery;
#[path = "boundary/recovery_observations.rs"]
mod recovery_observations;
#[path = "boundary/restart_admission.rs"]
mod restart_admission;
#[path = "boundary/restart_attempt.rs"]
mod restart_attempt;
#[path = "boundary/restart_dispatch.rs"]
mod restart_dispatch;
#[path = "boundary/restart_dispatch_record.rs"]
mod restart_dispatch_record;
#[path = "boundary/restart_pin.rs"]
mod restart_pin;
#[path = "boundary/restart_plan.rs"]
mod restart_plan;
#[path = "boundary/restart_predecessor.rs"]
mod restart_predecessor;
#[path = "boundary/restart_ready.rs"]
mod restart_ready;
#[path = "boundary/restart_receipt.rs"]
mod restart_receipt;
#[path = "boundary/restart_rollback.rs"]
mod restart_rollback;
#[path = "boundary/restart_work.rs"]
mod restart_work;
#[path = "boundary/retained_provider_readback.rs"]
mod retained_provider_readback;
#[path = "boundary/retained_retry.rs"]
mod retained_retry;
#[path = "boundary/retained_revive_agents.rs"]
mod retained_revive_agents;
#[path = "boundary/retired_sandbox.rs"]
mod retired_sandbox;
#[path = "boundary/retirement_credential_marker.rs"]
mod retirement_credential_marker;
#[path = "boundary/retirement_parent_custody.rs"]
mod retirement_parent_custody;
#[path = "boundary/retirement_prefetch.rs"]
mod retirement_prefetch;
#[path = "boundary/retry_audit.rs"]
mod retry_audit;
#[path = "boundary/retry_audit_telemetry.rs"]
mod retry_audit_telemetry;
#[path = "boundary/retry_history.rs"]
mod retry_history;
#[path = "boundary/runtime_attachment.rs"]
mod runtime_attachment;
#[path = "boundary/runtime_cutover.rs"]
mod runtime_cutover;
#[path = "boundary/runtime_route.rs"]
mod runtime_route;
#[path = "boundary/runtime_selection.rs"]
mod runtime_selection;
#[path = "boundary/sandbox_collections.rs"]
mod sandbox_collections;
#[path = "boundary/sandbox_control_authority.rs"]
mod sandbox_control_authority;
#[path = "boundary/sandbox_record_fields.rs"]
mod sandbox_record_fields;
#[path = "boundary/segment_collection_lookup.rs"]
mod segment_collection_lookup;
#[path = "boundary/sign_in_publication.rs"]
mod sign_in_publication;
#[path = "boundary/skill_claim.rs"]
mod skill_claim;
#[path = "boundary/skill_claim_effects.rs"]
mod skill_claim_effects;
#[path = "boundary/skill_result_fence.rs"]
mod skill_result_fence;
#[path = "boundary/stale_turn_visits.rs"]
mod stale_turn_visits;
#[path = "boundary/startup_claim.rs"]
mod startup_claim;
#[path = "boundary/startup_containment.rs"]
mod startup_containment;
#[path = "boundary/startup_custody.rs"]
mod startup_custody;
#[path = "boundary/startup_parents.rs"]
mod startup_parents;
#[path = "boundary/startup_publication.rs"]
mod startup_publication;
#[path = "boundary/startup_readback.rs"]
mod startup_readback;
#[path = "boundary/startup_ready.rs"]
mod startup_ready;
#[path = "boundary/startup_source.rs"]
mod startup_source;
#[path = "boundary/startup_write.rs"]
mod startup_write;
#[path = "boundary/stop_evidence.rs"]
mod stop_evidence;
#[path = "boundary/stop_runtime.rs"]
mod stop_runtime;
#[path = "boundary/title_history.rs"]
mod title_history;
#[path = "boundary/transaction_publication.rs"]
mod transaction_publication;
#[path = "boundary/transaction_terminal.rs"]
mod transaction_terminal;
#[path = "boundary/unpublished_recovery_admission.rs"]
mod unpublished_recovery_admission;
#[path = "boundary/work_discovery.rs"]
mod work_discovery;
#[path = "boundary/work_discovery_documents.rs"]
mod work_discovery_documents;
#[path = "boundary/workspace_control.rs"]
mod workspace_control;

#[path = "boundary/agent_log_encoding.rs"]
mod agent_log_encoding;
#[path = "boundary/agent_purged_message.rs"]
mod agent_purged_message;
#[path = "boundary/agent_startup_application.rs"]
mod agent_startup_application;
#[path = "boundary/agent_startup_attempt.rs"]
mod agent_startup_attempt;
#[path = "boundary/agent_startup_claim.rs"]
mod agent_startup_claim;
#[path = "boundary/agent_startup_failure_class.rs"]
mod agent_startup_failure_class;
#[path = "boundary/agent_startup_lineage.rs"]
mod agent_startup_lineage;
#[path = "boundary/agent_startup_notice.rs"]
mod agent_startup_notice;
#[path = "boundary/agent_startup_parent.rs"]
mod agent_startup_parent;
#[path = "boundary/agent_startup_projection.rs"]
mod agent_startup_projection;
#[path = "boundary/agent_startup_refusal.rs"]
mod agent_startup_refusal;
#[path = "boundary/agent_startup_reservation.rs"]
mod agent_startup_reservation;
#[path = "boundary/agent_startup_sign_in.rs"]
mod agent_startup_sign_in;
#[path = "boundary/agent_worktree_recovery.rs"]
mod agent_worktree_recovery;
#[path = "boundary/checkpoint_receipt.rs"]
mod checkpoint_receipt;
#[path = "boundary/checkpoint_tombstone.rs"]
mod checkpoint_tombstone;
#[path = "boundary/cold_allocation.rs"]
mod cold_allocation;
#[path = "boundary/command_successor.rs"]
mod command_successor;
#[path = "boundary/create_progress.rs"]
mod create_progress;
#[path = "boundary/home_backup_codec.rs"]
mod home_backup_codec;
#[path = "boundary/home_backup_retention.rs"]
mod home_backup_retention;
#[path = "boundary/home_backup_retirement.rs"]
mod home_backup_retirement;
#[path = "boundary/image_update_batch.rs"]
mod image_update_batch;
#[path = "boundary/image_update_followup.rs"]
mod image_update_followup;
#[path = "boundary/image_update_permits.rs"]
mod image_update_permits;
#[path = "boundary/image_update_recovery.rs"]
mod image_update_recovery;
#[path = "boundary/image_update_request.rs"]
mod image_update_request;
#[path = "boundary/launch_repair_readback.rs"]
mod launch_repair_readback;
#[path = "boundary/lifecycle_claims.rs"]
mod lifecycle_claims;
#[path = "boundary/lifecycle_cleanup.rs"]
mod lifecycle_cleanup;
#[path = "boundary/lifecycle_publication.rs"]
mod lifecycle_publication;
#[path = "boundary/lifecycle_readback.rs"]
mod lifecycle_readback;
#[path = "boundary/lifecycle_winner.rs"]
mod lifecycle_winner;
#[path = "boundary/lifecycle_writes.rs"]
mod lifecycle_writes;
#[path = "boundary/lost_revive.rs"]
mod lost_revive;
#[path = "boundary/operation_phase.rs"]
mod operation_phase;
#[path = "boundary/operator_retirement.rs"]
mod operator_retirement;
#[path = "boundary/phase_write.rs"]
mod phase_write;
#[path = "boundary/receiver_incarnation.rs"]
mod receiver_incarnation;
#[path = "boundary/reopen_refusal.rs"]
mod reopen_refusal;
#[path = "boundary/retained_revive_dispatch.rs"]
mod retained_revive_dispatch;
#[path = "boundary/retained_transition_permit.rs"]
mod retained_transition_permit;
#[path = "boundary/revive_command_settlement.rs"]
mod revive_command_settlement;
#[path = "boundary/sandbox_operation_claims.rs"]
mod sandbox_operation_claims;
#[path = "boundary/sandbox_operation_completion.rs"]
mod sandbox_operation_completion;
#[path = "boundary/sandbox_recovery_pause.rs"]
mod sandbox_recovery_pause;
#[path = "boundary/scripted_server.rs"]
mod scripted_server;
#[path = "boundary/server_conditions.rs"]
mod server_conditions;
#[path = "boundary/stale_turns.rs"]
mod stale_turns;
#[path = "boundary/stored_enum.rs"]
mod stored_enum;
#[path = "boundary/trigger_first_message_attachment.rs"]
mod trigger_first_message_attachment;
#[path = "boundary/trigger_first_message_execution.rs"]
mod trigger_first_message_execution;
#[path = "boundary/trigger_first_message_projection.rs"]
mod trigger_first_message_projection;
#[path = "boundary/trigger_first_messages.rs"]
mod trigger_first_messages;
#[path = "boundary/unanswered_reads.rs"]
mod unanswered_reads;

#[path = "boundary/stop_receipt.rs"]
mod stop_receipt;

#[path = "boundary/startup_failure_custody.rs"]
mod startup_failure_custody;

#[path = "boundary/command_custody.rs"]
mod command_custody;

#[path = "boundary/removed_checkout.rs"]
mod removed_checkout;

#[path = "boundary/agent_tool_open_admission.rs"]
mod agent_tool_open_admission;
#[path = "boundary/checkpoint_publication_replay.rs"]
mod checkpoint_publication_replay;

#[path = "boundary/agent_tool_attachment_admission.rs"]
mod agent_tool_attachment_admission;
