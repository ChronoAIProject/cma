use cma_kit_mongo::transactions::CommitResolution;
use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    sandbox_usage::{Allocation, SandboxUsage, UsageEvent, UsageEventKind, UsageTotals},
    usage_persistence::{event_indexes, state_indexes},
    usage_record_codec::{event_document, read_event, read_state, state_document},
    usage_store_rules::{
        usage_batch_write, usage_expected_source, usage_legacy_mode, usage_lifecycle_admission,
        usage_needs_rebaseline, usage_observation_action, usage_parent_matches, usage_prior,
        usage_replace_applied, usage_save_commit, usage_save_disposition,
        usage_save_expected_revision, usage_saved_parent, usage_saved_revision, usage_state_fence,
        LifecycleDecoder, SavedUsageParent, UsageBatchWrite, UsageCommitAction, UsageEventTag,
        UsageObservationAction, UsagePrior, UsageRecordMode, UsageSaveStage,
        UsageStateFence,
    },
};
use mongodb::bson::{doc, Bson};

fn state() -> SandboxUsage {
    SandboxUsage {
        sandbox_id: SandboxId("sbx_00000000000000000000000000000001".into()),
        owner: SubjectId("fixture-owner".into()),
        name: "Fixture Sandbox".into(),
        status: "active".into(),
        allocation: Allocation {
            running: true,
            cpu_millis: 1000,
            memory_mib: 1024,
            disk_gib: 1,
        },
        created_at: 100,
        tracking_started_at: 100,
        last_observed_at: 120,
        source_seq: 4,
        source_revision: 6,
        revision: 3,
        has_started: true,
        complete_lifecycle: true,
        totals: UsageTotals::default(),
    }
}

#[test]
fn usage_state_keeps_original_id_owner_and_signed_revision() {
    let state = state();
    let mut row = state_document(&state, 1).unwrap();
    assert_eq!(
        row.get_str("_id").unwrap(),
        "sbx_00000000000000000000000000000001"
    );
    assert_eq!(row.get_str("owner").unwrap(), "fixture-owner");
    assert_eq!(row.get("revision"), Some(&Bson::Int64(3)));
    assert_eq!(read_state(&row, 1).unwrap(), state);
    row.insert("document_schema_version", 1_i32);
    assert_eq!(read_state(&row, 1).unwrap(), state);
    row.insert("revision", 3_i32);
    assert_eq!(
        read_state(&row, 1).unwrap_err(),
        "usage query fields disagree with record"
    );
    row.insert("revision", 3_i64);
    row.insert("owner", "foreign");
    assert_eq!(
        read_state(&row, 1).unwrap_err(),
        "usage query fields disagree with record"
    );
    row.remove("document_schema_version");
    assert_eq!(
        read_state(&row, 1).unwrap_err(),
        "stored document has no schema version"
    );
}

#[test]
fn usage_event_keeps_signed_half_open_interval_and_scalar_delivery() {
    let state = state();
    let mut event = UsageEvent {
        sandbox_id: state.sandbox_id,
        owner: state.owner,
        revision: 3,
        source_seq: 4,
        kind: UsageEventKind::Checkpoint,
        started_at: 110,
        ended_at: 120,
        next_allocation: state.allocation.clone(),
        quantity: state.allocation.usage(10).unwrap(),
        allocation: state.allocation,
        status: state.status,
    };
    let mut row = event_document(&event, 1).unwrap();
    assert_eq!(
        row.get_str("_id").unwrap(),
        "cma-usage:sbx_00000000000000000000000000000001:3"
    );
    assert_eq!(row.get("started_at"), Some(&Bson::Int64(110)));
    assert_eq!(row.get("ended_at"), Some(&Bson::Int64(120)));
    assert_eq!(row.get("billing_delivered"), Some(&Bson::Boolean(false)));
    assert_eq!(row.get("billing_retry_at"), Some(&Bson::Int64(0)));
    assert_eq!(row.get("billing_lease_until"), Some(&Bson::Int64(0)));
    assert_eq!(read_event(&row, 1).unwrap(), event);
    row.insert("ended_at", 121_i64);
    assert_eq!(
        read_event(&row, 1).unwrap_err(),
        "usage event query fields disagree with record"
    );
    event.ended_at = u64::MAX;
    assert_eq!(
        event_document(&event, 1).unwrap_err(),
        "usage end exceeds the BSON integer range"
    );
    event.revision = u64::MAX;
    assert_eq!(
        event_document(&event, 1).unwrap_err(),
        "usage revision exceeds the BSON integer range"
    );
}

#[test]
fn usage_index_set_preserves_the_existing_collection_fields_and_order() {
    let [state] = state_indexes();
    assert_eq!(state.keys, doc! {"owner":1,"_id":1});
    let [ledger, owner, delivery] = event_indexes();
    assert_eq!(ledger.keys, doc! {"sandbox_id":1,"revision":1});
    assert_eq!(owner.keys, doc! {"owner":1,"ended_at":1});
    assert_eq!(
        delivery.keys,
        doc! {"billing_delivered":1,"billing_retry_at":1,"ended_at":1,"_id":1}
    );
}

#[test]
fn usage_lifecycle_modes_dispatch_from_the_original_event_and_watermark() {
    assert!(matches!(
        usage_lifecycle_admission(false, UsageEventTag::Other),
        Some(LifecycleDecoder::Ordinary)
    ));
    assert!(matches!(
        usage_lifecycle_admission(true, UsageEventTag::AccessRevision),
        Some(LifecycleDecoder::AccessGrant)
    ));
    assert!(usage_lifecycle_admission(true, UsageEventTag::Other).is_none());
    assert_eq!(usage_expected_source(9, Some(7), 10), (8, 7));
    assert_eq!(usage_expected_source(0, None, 10), (0, 10));
    assert!(!usage_needs_rebaseline(None, (4, 6)));
    assert!(!usage_needs_rebaseline(Some((4, 6)), (4, 6)));
    assert!(usage_needs_rebaseline(Some((4, 5)), (4, 6)));
    assert!(usage_parent_matches(("owner", 33), ("owner", 33)));
    assert!(!usage_parent_matches(("owner", 34), ("owner", 33)));
    assert!(matches!(
        usage_observation_action(usage_legacy_mode(false)),
        UsageObservationAction::Standard { checkpoint: false }
    ));
    assert!(matches!(
        usage_observation_action(usage_legacy_mode(true)),
        UsageObservationAction::Standard { checkpoint: true }
    ));
    assert!(matches!(
        usage_observation_action(UsageRecordMode::FundedCheckpoint),
        UsageObservationAction::Funded
    ));
    assert!(matches!(
        usage_observation_action(UsageRecordMode::CaptureCheckpoint),
        UsageObservationAction::Capture
    ));
}

#[test]
fn usage_batch_preserves_prefetched_absence_and_exact_replacement_fence() {
    assert!(matches!(usage_prior::<u64>(None), UsagePrior::Read));
    assert!(matches!(
        usage_prior::<u64>(Some(None)),
        UsagePrior::Supplied(None)
    ));
    assert!(matches!(
        usage_prior(Some(Some(9u64))),
        UsagePrior::Supplied(Some(9))
    ));
    assert!(matches!(
        usage_state_fence("sandbox", "owner", None),
        UsageStateFence::Insert
    ));
    assert!(matches!(
        usage_state_fence("sandbox", "owner", Some(7)),
        UsageStateFence::Replace {
            id: "sandbox",
            owner: "owner",
            revision: 7
        }
    ));
    assert!(!usage_replace_applied(0));
    assert!(usage_replace_applied(1));
    assert!(!usage_replace_applied(2));
    assert!(matches!(usage_batch_write(0), UsageBatchWrite::None));
    assert!(matches!(usage_batch_write(1), UsageBatchWrite::Single));
    assert!(matches!(
        usage_batch_write(2),
        UsageBatchWrite::Multiple { ordered: true }
    ));
}

#[test]
fn usage_saved_readback_and_commit_preserve_original_errors_and_retry_order() {
    assert!(!usage_saved_revision(6, 6));
    assert!(usage_saved_revision(7, 6));
    assert!(usage_save_expected_revision(Some(6), 6));
    assert!(!usage_save_expected_revision(None, 6));
    let expected = SavedUsageParent {
        revision: 7,
        owner: "owner",
        created_at: "original",
    };
    let foreign = SavedUsageParent {
        revision: 7,
        owner: "foreign",
        created_at: "original",
    };
    let drift = SavedUsageParent {
        revision: 7,
        owner: "owner",
        created_at: "changed",
    };
    assert!(usage_saved_parent(&expected, &expected));
    assert!(!usage_saved_parent(&expected, &foreign));
    assert!(!usage_saved_parent(&expected, &drift));
    let open_error = usage_save_disposition(UsageSaveStage::Open, true);
    let apply_error = usage_save_disposition(UsageSaveStage::Apply, false);
    assert!(open_error.retry && !open_error.abort && !apply_error.retry && apply_error.abort);
    assert!(matches!(
        usage_save_commit(CommitResolution::<&str>::Committed),
        UsageCommitAction::ReturnSuccess
    ));
    assert!(matches!(
        usage_save_commit(CommitResolution::Retry("known abort")),
        UsageCommitAction::Retry
    ));
    assert!(matches!(
        usage_save_commit(CommitResolution::Unknown("uncertain")),
        UsageCommitAction::ReturnError("uncertain")
    ));
    assert!(matches!(
        usage_save_commit(CommitResolution::Failed("failed")),
        UsageCommitAction::ReturnError("failed")
    ));
}
