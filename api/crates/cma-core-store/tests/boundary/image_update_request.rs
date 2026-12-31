use super::image_update_permits::{original, sandbox, ORIGINAL};
use super::retained_revive_readback::unreachable_session;
use super::sandbox_operation_completion::update;
use cma_core_store::sandbox_transactions::image_update_admission::rules::AdmissionFence;
use cma_core_store::sandbox_transactions::image_update_followup_rules::StoredOwnerEpoch;
use cma_core_store::sandbox_transactions::image_update_permits::ImageUpdateTarget;
use cma_core_store::sandbox_transactions::image_update_request::{
    admitted_fields, cleared_fields, copy_maintenance_evidence, followup_request, followup_row,
    idle_credential, kept_claim, open_image_followup, original_runtime, read_image_update_intent,
    request_continues, request_fits_sandbox, revived_row, rotating_successor, with_evidence,
    ActiveImageUpdate, ActiveUpdateCalls, ImageUpdateIntent, PausedImageUpdate, PausedUpdateCalls,
};
use cma_core_store::sandbox_transactions::image_update_request_rules::{
    admission_fence, evidence_write, intent_write, owner_epoch_is_current, target_generation,
    EvidenceWrite, IntentWrite,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Sandbox, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxStatus,
};
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};

const TARGET: &str =
    "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const AT: &str = "2026-01-02T00:00:00Z";
const CLOCK: &str = "1970-01-01T00:00:01Z";

fn immutable(image: &str) -> bool {
    image.contains("@sha256:")
}

fn is_conflict<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn is_corrupt<T>(result: Result<T, ApplyError>) -> bool {
    matches!(
        result,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    )
}

/// The published Revive of the original image.
fn revive() -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "first".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        100,
    )
    .unwrap()
}

/// An Active Sandbox that runs its original image on a native Home.
fn active() -> Sandbox {
    let mut active = sandbox(&update(OpExecPhase::Executing));
    active.status = SandboxStatus::Active;
    active.lifecycle.suspended_runtime = None;
    active.lifecycle.home_recovery = None;
    let mut runtime = original();
    runtime.boot_id = Some("a".repeat(32));
    active.runtime = Some(runtime);
    active.credential.delivered = active.credential.current.is_some();
    active.work.next_fence = active.work.next_fence.max(1);
    active.hydrate_operation_lease(Some(revive()));
    active
}

/// The same Sandbox with a target that waited for the Revive.
fn waiting() -> Sandbox {
    let mut waiting = active();
    waiting
        .hydrate_pending_followup_update(Some(TARGET.into()))
        .unwrap();
    waiting
}

fn intent() -> ImageUpdateIntent {
    ImageUpdateIntent {
        request_id: "request".into(),
        target_image: TARGET.into(),
        original_image: ORIGINAL.into(),
        first_leg_id: "first".into(),
        first_leg_fence: i64::try_from(revive().originating_fence()).unwrap(),
    }
}

fn published(intent: &ImageUpdateIntent) -> Document {
    doc! {
        "op_image_update_intent": serialize_to_document(intent).unwrap(),
        "op_committed_phase": "executing",
        "op_terminal_result": {"op_fence": i64::try_from(revive().op_fence).unwrap()},
    }
}

fn derived() -> String {
    revive()
        .effect_keys(active().id.as_str())
        .supervisor_operation_key("update.admit_followup")
        .to_string()
}

fn asked(operation_id: &str) -> ActiveImageUpdate<'_> {
    ActiveImageUpdate {
        request_id: "request",
        operation_id,
        target_image: TARGET,
        owner_member: "member",
        owner_epoch: 3,
        admitted_at_ms: 1_000,
        at: AT,
    }
}

fn paused(evidence: Option<&Sandbox>) -> PausedImageUpdate<'_> {
    PausedImageUpdate {
        request_id: "request",
        first_leg_id: "first",
        target_image: TARGET,
        owner_member: "member",
        owner_epoch: 3,
        admitted_at_ms: 1_000,
        at: AT,
        evidence,
    }
}

fn paused_calls(store: &()) -> PausedUpdateCalls<'_, ()> {
    PausedUpdateCalls {
        store,
        immutable_image: immutable,
        stored_version: |_| panic!("no Revive was admitted"),
        admit_revive: |_, _, _, _| Box::pin(async { panic!("the request was refused") }),
    }
}

fn paused_sandbox() -> Sandbox {
    let mut paused = active();
    paused.status = SandboxStatus::Paused;
    paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
    paused
}

#[tokio::test]
async fn a_refused_request_reaches_no_store() {
    let (_, core, mut session) = unreachable_session().await;
    let current = paused_sandbox();
    type Change = fn(&mut PausedImageUpdate<'_>);
    let changes: [Change; 5] = [
        |request| request.request_id = "",
        |request| request.first_leg_id = "",
        |request| request.first_leg_id = "request",
        |request| request.target_image = ORIGINAL,
        |request| request.target_image = "runtime:latest",
    ];
    for change in changes {
        let mut request = paused(None);
        change(&mut request);
        let staged =
            core.stage_paused_image_update(&mut session, &current, request, paused_calls(&()));
        assert!(is_conflict(staged.await));
    }
    // An accepted request asks the caller for the Revive, and its refusal ends the admission.
    let calls = PausedUpdateCalls {
        admit_revive: |_, _, current, request| {
            Box::pin(async move {
                assert_eq!(current.status, SandboxStatus::Paused);
                assert_eq!((request.first_leg_id, request.owner_epoch), ("first", 3));
                Err(ApplyError::Domain(SandboxStoreError::NotFound))
            })
        },
        ..paused_calls(&())
    };
    let staged = core.stage_paused_image_update(&mut session, &current, paused(None), calls);
    assert!(matches!(
        staged.await,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
}

#[tokio::test]
async fn only_a_paused_sandbox_starts_with_a_revive() {
    let (_, core, mut session) = unreachable_session().await;
    let mut unretained = paused_sandbox();
    unretained.lifecycle.suspended_runtime = None;
    let mut mutable = paused_sandbox();
    let runtime = mutable.lifecycle.suspended_runtime.as_mut().unwrap();
    runtime.runtime_version = "runtime:latest".into();
    for current in [&active(), &unretained, &mutable] {
        let staged =
            core.stage_paused_image_update(&mut session, current, paused(None), paused_calls(&()));
        assert!(is_conflict(staged.await));
    }
}

#[tokio::test]
async fn an_unread_sandbox_is_not_updated() {
    let (_, core, mut session) = unreachable_session().await;
    let calls = ActiveUpdateCalls {
        store: &(),
        immutable_image: immutable,
        decode: |_| panic!("no row was read"),
        encode: |_| panic!("nothing was admitted"),
        fence_idle: |_, _, _, _| Box::pin(async { panic!("nothing was admitted") }),
        record_saved: |_, _, _, _| Box::pin(async { panic!("nothing was written") }),
        append_event: |_, _, _, _| Box::pin(async { panic!("nothing was written") }),
    };
    let expected = active();
    let staged =
        core.stage_active_image_update(&mut session, &expected, asked("next"), None, calls);
    assert!(matches!(staged.await, Err(ApplyError::Driver(_))));
}

#[test]
fn a_request_names_two_images() {
    let read = |change: fn(&mut ImageUpdateIntent)| {
        let mut changed = intent();
        change(&mut changed);
        read_image_update_intent(&published(&changed), immutable)
    };
    assert_eq!(read(|_| {}).ok(), Some(Some(intent())));
    for change in [
        (|intent| intent.request_id.clear()) as fn(&mut ImageUpdateIntent),
        |intent| intent.first_leg_id.clear(),
        |intent| intent.first_leg_id = "request".into(),
        |intent| intent.original_image = TARGET.into(),
        |intent| intent.original_image = "runtime:latest".into(),
        |intent| intent.target_image = "runtime:latest".into(),
    ] {
        assert!(is_corrupt(read(change)));
    }
}

#[test]
fn a_stored_request_needs_its_revive() {
    assert_eq!(
        read_image_update_intent(&doc! {}, immutable).ok(),
        Some(None)
    );
    for fence in [0, -1] {
        let mut unfenced = intent();
        unfenced.first_leg_fence = fence;
        assert!(is_corrupt(read_image_update_intent(
            &published(&unfenced),
            immutable
        )));
    }
    for damaged in [Bson::Null, Bson::Document(doc! {"request_id": "request"})] {
        let row = doc! {"op_image_update_intent": damaged};
        assert!(is_corrupt(read_image_update_intent(&row, immutable)));
    }
}

#[test]
fn a_request_without_an_epoch_needs_a_row_without_one() {
    let (current, lease) = (paused_sandbox(), revive());
    let row = |owner_epoch, epoch: Document| {
        let mut request = paused(None);
        request.owner_epoch = owner_epoch;
        let expected = doc! {
            "owner": current.owner.as_str(),
            "revision": 9_i64,
            "pending_followup_update": TARGET,
            "$expr": {"$and": [
                epoch,
                {"$eq": ["$op_lease", {"$literal": serialize_to_bson(&lease).unwrap()}]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            ]},
        };
        assert_eq!(
            revived_row(&current, 9, &lease, request).ok(),
            Some(expected)
        );
    };
    row(
        0,
        doc! {"$in": [{"$type": "$owner_epoch"}, ["missing", "null"]]},
    );
    row(3, doc! {"$eq": ["$owner_epoch", 3_i64]});
    let mut request = paused(None);
    request.owner_epoch = u64::MAX;
    assert!(is_corrupt(revived_row(&current, 9, &lease, request)));
    assert!(is_corrupt(revived_row(
        &current,
        u64::MAX,
        &lease,
        paused(None)
    )));
}

#[test]
fn an_unwritten_request_names_its_reason() {
    for (outcome, written) in [
        (TransitionOutcome::Applied, IntentWrite::Stored),
        (TransitionOutcome::StaleFence, IntentWrite::Conflict),
        (TransitionOutcome::Superseded, IntentWrite::Busy),
    ] {
        assert_eq!(intent_write(outcome), written);
    }
}

fn request() -> SandboxRuntimeUpdateRequest {
    SandboxRuntimeUpdateRequest {
        target_version: TARGET.into(),
        requested_at: AT.into(),
        automatic: false,
        started_at: None,
        completed_at: None,
        failed_at: None,
        failure: None,
        retained_transition: None,
    }
}

fn with_request(mut sandbox: Sandbox, request: SandboxRuntimeUpdateRequest) -> Sandbox {
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: AT.into(),
        observed_version: TARGET.into(),
        request: Some(request),
    });
    sandbox
}

#[test]
fn an_absent_field_is_removed() {
    let write = || doc! {"$set": {"op_image_update_intent": {"request_id": "request"}}};
    let set = |mutation: &Document| {
        let set = mutation.get_document("$set").unwrap();
        set.keys().cloned().collect::<Vec<_>>()
    };
    let recorded = with_request(paused_sandbox(), request());
    let stored = with_evidence(write(), &recorded, 5).ok().unwrap();
    assert_eq!(
        set(&stored),
        [
            "op_image_update_intent",
            "document_schema_version",
            "record.lifecycle.runtime_update"
        ]
    );
    let update = serialize_to_bson(&recorded.lifecycle.runtime_update).unwrap();
    let fields = stored.get_document("$set").unwrap();
    assert_eq!(fields.get("record.lifecycle.runtime_update"), Some(&update));
    assert_eq!(fields.get_i64("document_schema_version").ok(), Some(5));
    assert_eq!(
        stored.get_document("$unset").unwrap(),
        &doc! {
            "record.lifecycle.runtime_migration_admission": "",
            "record.lifecycle.custom_runtime": "",
        }
    );
    let absent = with_evidence(write(), &paused_sandbox(), 1).ok().unwrap();
    assert_eq!(
        set(&absent),
        ["op_image_update_intent", "document_schema_version"]
    );
    assert_eq!(absent.get_document("$unset").unwrap().len(), 3);
    assert_eq!(evidence_write(Some(1)), EvidenceWrite::Store(1));
    assert_eq!(evidence_write(None::<i32>), EvidenceWrite::Remove);
}

#[test]
fn only_a_rotating_sandbox_takes_the_recovery() {
    let mut evidence = with_request(active(), request());
    evidence.lifecycle.home_recovery = sandbox(&update(OpExecPhase::Executing))
        .lifecycle
        .home_recovery;
    assert!(evidence.lifecycle.home_recovery.is_some());
    for status in [SandboxStatus::Rotating, SandboxStatus::Reviving] {
        let mut next = active();
        next.status = status;
        copy_maintenance_evidence(&mut next, &evidence);
        assert_eq!(
            next.lifecycle.runtime_update,
            evidence.lifecycle.runtime_update
        );
        assert_eq!(
            next.lifecycle.home_recovery.is_some(),
            status == SandboxStatus::Rotating
        );
    }
}

#[test]
fn a_recorded_target_continues_after_its_revive() {
    let expected = waiting();
    let followup = open_image_followup(&expected).ok().unwrap().unwrap();
    assert_eq!(followup.target_image, TARGET);
    assert_eq!(followup.revive, &revive());
    let nothing = |sandbox: &Sandbox| matches!(open_image_followup(sandbox), Ok(None));
    assert!(nothing(&active()));
    let mut reviving = waiting();
    reviving.status = SandboxStatus::Reviving;
    assert!(nothing(&reviving));
    let mut unnumbered = waiting();
    unnumbered.hydrate_operation_lease(None);
    let mut pausing = waiting();
    let mut lease = revive();
    lease.op_kind = MajorOpKind::PauseSandbox;
    pausing.hydrate_operation_lease(Some(lease));
    for refused in [&unnumbered, &pausing] {
        assert!(is_conflict(open_image_followup(refused)));
    }
}

#[test]
fn a_followup_takes_the_stored_request() {
    let expected = waiting();
    let followup = open_image_followup(&expected).ok().unwrap().unwrap();
    let take = |row: &Document, at| followup_request(row, &expected, &followup, at, immutable);
    let request = take(&published(&intent()), 1_000).ok().unwrap();
    assert_eq!(request.request_id, "request");
    assert_eq!(request.operation_id, derived());
    assert_eq!(request.at, CLOCK);
    assert!(is_conflict(take(&doc! {}, 1_000)));
    assert!(is_conflict(take(&published(&intent()), -1)));
}

#[test]
fn each_read_names_the_expected_row() {
    let expected = waiting();
    let followup = open_image_followup(&expected).ok().unwrap().unwrap();
    assert_eq!(
        followup_row(&expected, &followup),
        doc! {
            "_id": expected.id.as_str(),
            "owner": expected.owner.as_str(),
            "status": "active",
            "op_lease.op_id": "first",
            "pending_followup_update": TARGET,
        }
    );
    assert_eq!(
        idle_credential(&expected),
        doc! {
            "_id": expected.id.as_str(),
            "channel_reuse_cleanup_execution": {"$exists": false},
            "$expr": {"$or": [
                {"$in": [{"$type": "$credential_maintenance"}, ["missing", "null"]]},
                {"$and": [
                    {"$in": [{"$type": "$credential_maintenance.lease_until_ms"}, ["int", "long"]]},
                    {"$lte": ["$credential_maintenance.lease_until_ms", {"$toLong": "$$NOW"}]},
                ]},
            ]},
        }
    );
}

#[test]
fn only_an_unchanged_active_sandbox_is_updated() {
    let current = active();
    let fits = |current: &Sandbox, expected: &Sandbox, request: ActiveImageUpdate<'_>| {
        request_fits_sandbox(current, expected, request, immutable)
    };
    assert!(fits(&current, &current, asked("next")));
    let mut other = current.clone();
    other.revision += 1;
    assert!(!fits(&current, &other, asked("next")));
    let mut pausing = current.clone();
    pausing.status = SandboxStatus::Paused;
    assert!(!fits(&pausing, &pausing, asked("next")));
    type Change = fn(&mut ActiveImageUpdate<'_>);
    let changes: [Change; 6] = [
        |request| request.request_id = "",
        |request| request.operation_id = "",
        |request| request.owner_member = "",
        |request| request.admitted_at_ms = 0,
        |request| request.owner_epoch = 0,
        |request| request.target_image = "runtime:latest",
    ];
    for change in changes {
        let mut request = asked("next");
        change(&mut request);
        assert!(!fits(&current, &current, request));
    }
}

#[test]
fn the_row_keeps_the_owner_epoch() {
    use StoredOwnerEpoch::{Missing, Other, Signed};
    for (stored, requested, current) in [
        (Signed(3), 3, true),
        (Signed(3), 2, false),
        (Missing, 1, true),
        (Missing, 3, false),
        (Signed(0), 0, false),
        (Signed(-1), u64::MAX, false),
        (Other, 1, false),
    ] {
        assert_eq!(owner_epoch_is_current(stored, requested), current);
    }
}

#[test]
fn the_replaced_runtime_is_booted_and_numbered() {
    let current = active();
    let found = |current: &Sandbox, target| original_runtime(current, target, immutable).cloned();
    assert_eq!(found(&current, TARGET), current.runtime);
    assert_eq!(found(&current, ORIGINAL), None);
    let changes: [fn(&mut Sandbox); 5] = [
        |sandbox| sandbox.runtime = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().runtime_id.clear(),
        |sandbox| sandbox.runtime.as_mut().unwrap().boot_id = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().provision_generation = Some(0),
        |sandbox| sandbox.runtime.as_mut().unwrap().runtime_version = "runtime:latest".into(),
    ];
    for change in changes {
        let mut changed = current.clone();
        change(&mut changed);
        assert_eq!(found(&changed, TARGET), None);
    }
}

#[test]
fn a_request_continues_only_as_itself() {
    let (current, operation) = (waiting(), derived());
    let runtime = original();
    let continues = |row: &Document, current: &Sandbox, request: ActiveImageUpdate<'_>| {
        request_continues(row, current, &runtime, request, immutable)
    };
    let row = published(&intent());
    assert!(matches!(
        continues(&row, &current, asked(&operation)),
        Ok(true)
    ));
    // Without a recorded target the stored request is not read.
    assert!(matches!(
        continues(&doc! {}, &active(), asked("next")),
        Ok(true)
    ));
    assert!(is_conflict(continues(
        &doc! {},
        &current,
        asked(&operation)
    )));
    let refused = |row: &Document, current: &Sandbox, request| {
        assert!(matches!(continues(row, current, request), Ok(false)));
    };
    refused(&row, &current, asked("next"));
    let mut foreign = asked(&operation);
    foreign.request_id = "another";
    refused(&row, &current, foreign);
    let mut retargeted = asked(&operation);
    retargeted.target_image = "runtime@sha256:c";
    refused(&row, &current, retargeted);
    for (field, value) in [
        (
            "op_committed_phase",
            Bson::String("fencing_rollback".into()),
        ),
        ("op_committed_phase", Bson::Null),
        (
            "op_terminal_result",
            Bson::Document(doc! {"op_fence": 99_i64}),
        ),
        ("op_terminal_result", Bson::Document(doc! {})),
    ] {
        let mut changed = row.clone();
        changed.insert(field, value);
        refused(&changed, &current, asked(&operation));
    }
    let changes: [fn(&mut ImageUpdateIntent); 4] = [
        |intent| intent.original_image = "runtime@sha256:c".into(),
        |intent| intent.target_image = "runtime@sha256:c".into(),
        |intent| intent.first_leg_id = "another".into(),
        |intent| intent.first_leg_fence += 1,
    ];
    for change in changes {
        let mut changed = intent();
        change(&mut changed);
        refused(&published(&changed), &current, asked(&operation));
    }
}

#[test]
fn an_update_needs_its_home() {
    let current = active();
    let claim = kept_claim(&current).unwrap();
    assert!(!claim.get_str("uid").unwrap().is_empty());
    assert!(!claim.get_str("resource_version").unwrap().is_empty());
    let changes: [fn(&mut Sandbox); 3] = [
        |sandbox| sandbox.lifecycle.home = None,
        |sandbox| sandbox.lifecycle.home.as_mut().unwrap().released = true,
        |sandbox| sandbox.lifecycle.home.as_mut().unwrap().receipt = None,
    ];
    for change in changes {
        let mut changed = current.clone();
        change(&mut changed);
        assert_eq!(kept_claim(&changed), None);
    }
}

#[test]
fn the_target_takes_an_unused_generation() {
    for (high_water, original, next) in [
        (6, Some(6), Some(7)),
        (4, Some(6), Some(7)),
        (6, Some(4), Some(7)),
        (6, None, Some(7)),
        (u64::MAX, Some(6), None),
        (6, Some(u64::MAX), None),
    ] {
        assert_eq!(target_generation(high_water, original), next);
    }
}

fn admitted(current: &Sandbox) -> (ActiveOpLease, ImageUpdateTarget) {
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        "next".into(),
        MajorOpKind::UpdateSandboxImage,
        "member".into(),
        1_000,
    )
    .unwrap();
    let target = ImageUpdateTarget {
        request_id: "request".into(),
        operation_id: lease.op_id.clone(),
        origin_fence: lease.originating_fence(),
        target_image: TARGET.into(),
        original: current.runtime.clone().unwrap(),
        generation: 7,
    };
    (lease, target)
}

#[test]
fn a_continued_update_starts_its_request() {
    let successor = |current: &Sandbox| {
        let (lease, target) = admitted(current);
        rotating_successor(current, &lease, &target, AT, None)
    };
    let started_at = |sandbox: &Sandbox| {
        let state = sandbox.lifecycle.runtime_update.as_ref().unwrap();
        state.request.as_ref().unwrap().started_at.clone()
    };
    let current = with_request(waiting(), request());
    let next = successor(&current).unwrap_or_else(|error| match error {
        ApplyError::Domain(error) => panic!("{error}"),
        ApplyError::Driver(error) => panic!("{error}"),
    });
    assert_eq!(started_at(&next).as_deref(), Some(AT));
    assert_eq!(next.status, SandboxStatus::Rotating);
    assert_eq!(next.revision, current.revision + 1);
    assert_eq!(next.pending_followup_update(), None);
    assert_eq!(next.operation_lease(), Some(&admitted(&current).0));
    assert_eq!(next.lifecycle.runtime_generation_high_water, 7);
    assert_eq!(next.lifecycle.rollback_image.as_deref(), Some(ORIGINAL));
    // A fresh update leaves the kept request to the maintenance.
    let fresh = successor(&with_request(active(), request())).ok().unwrap();
    assert_eq!(started_at(&fresh), None);
    let changes: [fn(&mut SandboxRuntimeUpdateRequest); 2] = [
        |request| request.completed_at = Some(AT.into()),
        |request| request.failed_at = Some(AT.into()),
    ];
    for change in changes {
        let mut ended = request();
        change(&mut ended);
        assert!(is_conflict(successor(&with_request(waiting(), ended))));
    }
}

#[test]
fn an_admission_writes_its_own_fields() {
    let current = active();
    let (_, target) = admitted(&current);
    let claim = kept_claim(&current).unwrap();
    assert_eq!(
        admitted_fields(&current, &target, 4, claim.clone()).ok(),
        Some(doc! {
            "shard_id": i32::from(layer2_core::sandbox_shard_id(current.id.as_str())),
            "owner_epoch": 4_i64,
            "runtime_generation": 7_i64,
            "runtime_image": ORIGINAL,
            "op_attempt": 0_i64,
            "rollback_image": ORIGINAL,
            "op_image_update_target": serialize_to_document(&target).unwrap(),
            "op_quiescence_target": {
                "kind": "allocation",
                "allocation_id": current.id.as_str(),
                "claim": claim,
                "controller": null,
            },
        })
    );
    let cleared = cleared_fields();
    assert!(cleared.values().all(|value| value.as_str() == Some("")));
    let mut names: Vec<_> = cleared.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "op_image_update_anchor_dispatch",
            "op_image_update_rollback",
            "op_image_update_start_anchor",
            "op_image_update_start_target",
            "op_image_update_suspend_anchor",
            "op_image_update_suspend_original",
            "op_image_update_suspend_rollback_source",
            "op_image_update_suspend_target",
            "op_image_update_target_dispatch",
            "op_retry_at_ms",
            "op_rollback_cause",
            "pending_followup_update",
        ]
    );
}

#[test]
fn the_fence_keeps_its_answer() {
    assert!(matches!(
        admission_fence(FenceCheck::Current),
        AdmissionFence::Current
    ));
    assert!(matches!(
        admission_fence(FenceCheck::StaleFence),
        AdmissionFence::Stale
    ));
    assert!(matches!(
        admission_fence(FenceCheck::Superseded),
        AdmissionFence::Superseded
    ));
}
