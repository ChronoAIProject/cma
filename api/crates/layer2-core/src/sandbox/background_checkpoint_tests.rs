use super::*;
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::lifecycle_test_support::{agent, checkpoint, sandbox, NOW};
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::store::{
    validate_checkpoint_mutation, validate_lifecycle_mutation, SandboxCheckpointMutation,
    SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
};
use crate::sandbox::SandboxHome;
use layer3_adapter::{
    CheckpointReceipt, HomeSnapshotExportConversation, HomeSnapshotExportJobReceipt,
    HomeSnapshotReceipt, HomeSnapshotViewReceipt, HomeVolumePolicy, HomeVolumeReceipt, WriterState,
};

const EXPIRES: &str = "2026-09-05T00:35:01Z";
const AFTER_EXPIRY: &str = "2026-09-05T00:36:01Z";
const HOLDER: &str = "background-worker";

fn active() -> Sandbox {
    let mut value = sandbox();
    value.runtime.as_mut().unwrap().provision_generation = Some(4);
    value.lifecycle.runtime_generation_high_water = 4;
    let mut home = SandboxHome::reserve(
        &value.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "cma-home-v1".into(),
            capacity_gib: 64,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "retained-home".into(),
        storage_generation: "original-storage-generation".into(),
    })
    .unwrap();
    value.lifecycle.home = Some(Box::new(home));
    value.validate().unwrap();
    value
}

fn plan(value: &Sandbox) -> SandboxBackgroundCheckpointPlan {
    let epoch = value.next_checkpoint_epoch().unwrap();
    SandboxBackgroundCheckpointPlan {
        snapshot: HomeSnapshotRequest {
            capture_id: format!("{}-checkpoint-{epoch}", value.id),
            epoch,
            home: value.lifecycle.home.as_ref().unwrap().attachment().unwrap(),
            snapshot_class: "cma-home-v1".into(),
        },
        runtime: value.runtime.clone().unwrap(),
        conversations: vec![HomeSnapshotConversationIdentity {
            agent_id: "agt_a".into(),
            conversation_id: "conversation-a".into(),
        }],
        image: format!("registry/runtime@sha256:{}", "a".repeat(64)),
    }
}

fn capture(value: &Sandbox) -> &SandboxBackgroundCheckpoint {
    value.lifecycle.background_checkpoint.as_deref().unwrap()
}

fn mutation(current: &Sandbox, next: Sandbox) -> SandboxLifecycleMutation {
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        appended_at: next.updated_at.clone(),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        events: Vec::new(),
    }
}

fn begin(value: &mut Sandbox) {
    let current = value.clone();
    value
        .begin_background_checkpoint(plan(value), NOW.into())
        .unwrap();
    validate_lifecycle_mutation(&current, &[], &mutation(&current, value.clone())).unwrap();
}

fn claim(value: &mut Sandbox) -> u64 {
    let current = value.clone();
    value
        .claim_background_checkpoint(HOLDER.into(), NOW.into(), EXPIRES.into())
        .unwrap();
    validate_lifecycle_mutation(&current, &[], &mutation(&current, value.clone())).unwrap();
    capture(value).work.lease.as_ref().unwrap().fence
}

fn advance(value: &mut Sandbox, progress: SandboxBackgroundCheckpointProgress) {
    let fence = claim(value);
    let current = value.clone();
    value
        .advance_background_checkpoint(progress, HOLDER, fence, NOW.into(), NOW.into())
        .unwrap();
    validate_lifecycle_mutation(&current, &[], &mutation(&current, value.clone())).unwrap();
}

fn snapshot_observation(value: &Sandbox, ready: bool) -> HomeSnapshotObservation {
    let request = &capture(value).plan.snapshot;
    HomeSnapshotObservation {
        receipt: HomeSnapshotReceipt {
            capture_id: request.capture_id.clone(),
            request_sha256: request.computed_sha256(),
            snapshot_reference: "snapshot".into(),
            snapshot_generation: "original-snapshot-uid".into(),
        },
        ready,
        captured_at: ready.then(|| NOW.into()),
    }
}

fn uploaded() -> Sandbox {
    let mut value = active();
    begin(&mut value);
    let mut progress = capture(&value).progress.clone();
    progress.snapshot = Some(snapshot_observation(&value, false));
    advance(&mut value, progress.clone());
    // Simulate a restart while CSI is still copying.
    value = serde_json::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
    progress.snapshot = Some(snapshot_observation(&value, true));
    advance(&mut value, progress.clone());
    let export = capture(&value).export_request().unwrap();
    let digest = export.computed_sha256().unwrap();
    progress.view = Some(HomeSnapshotViewObservation {
        receipt: HomeSnapshotViewReceipt {
            request_sha256: digest.clone(),
            volume_reference: format!("cma-view-{}", &digest[..52]),
            volume_generation: "view-uid".into(),
        },
        bound_volume: None,
    });
    advance(&mut value, progress.clone());
    // The exporter is admitted while the view still awaits a consumer.
    let job = capture(&value).job_request().unwrap();
    let digest = job.computed_sha256().unwrap();
    progress.job = Some(HomeSnapshotExportJobObservation {
        receipt: HomeSnapshotExportJobReceipt {
            request_sha256: digest.clone(),
            pod_reference: format!("cma-export-{}", &digest[..48]),
            pod_generation: "exporter-uid".into(),
        },
        view: progress.view.clone().unwrap(),
        phase: HomeSnapshotExportJobPhase::Pending,
    });
    advance(&mut value, progress.clone());
    progress.job.as_mut().unwrap().view.bound_volume = Some("derived-pv".into());
    progress.job.as_mut().unwrap().phase = HomeSnapshotExportJobPhase::Ready;
    advance(&mut value, progress.clone());
    progress.uploaded = Some(HomeSnapshotExportReceipt {
        request_sha256: export.computed_sha256().unwrap(),
        archive_bytes: 123,
        checkpoint: CheckpointReceipt {
            epoch: export.snapshot.epoch,
            object_reference: format!("home-{}.cma", "b".repeat(64)),
            sha256: "b".repeat(64),
            writers: WriterState::Resumed,
        },
        conversations: vec![HomeSnapshotExportConversation {
            identity: export.conversations[0].clone(),
            archive_sha256: "c".repeat(64),
        }],
    });
    advance(&mut value, progress);
    value
}

fn sealed(value: &Sandbox) -> SandboxCheckpointRef {
    let capture = capture(value);
    SandboxCheckpointRef::seal_export(
        &capture.export_request().unwrap(),
        capture.progress.uploaded.as_ref().unwrap(),
    )
    .unwrap()
}

#[test]
fn a_mutation_guard_refuses_a_running_checkpoint_that_has_changed() {
    let mut stored = active();
    begin(&mut stored);
    let guard = SandboxMutationGuard::capture(&stored);
    assert!(guard.matches(&stored));
    let edits: [fn(&mut SandboxBackgroundCheckpoint); 4] = [
        |running| running.progress.cancelled = true,
        |running| running.progress.published = true,
        |running| running.work.attempts += 1,
        |running| running.plan.runtime.boot_id = Some("other-boot".into()),
    ];
    for (index, edit) in edits.iter().enumerate() {
        let mut next = stored.clone();
        edit(next.lifecycle.background_checkpoint.as_mut().unwrap());
        assert!(!guard.matches(&next), "edit {index}");
    }
    stored.lifecycle.background_checkpoint = None;
    assert!(!guard.matches(&stored));
}

#[test]
fn background_checkpoint_keeps_admission_and_pause_available_and_freezes_plan() {
    let mut value = active();
    let work = value.work.clone();
    begin(&mut value);
    assert!(value.accepts_agent_and_workspace_admission());
    assert!(value.pause_eligibility().is_ok());
    assert!(value.lifecycle.checkpoint_capture.is_none());
    assert_eq!(value.work, work);
    let mut forged = value.clone();
    forged
        .lifecycle
        .background_checkpoint
        .as_mut()
        .unwrap()
        .plan
        .conversations
        .clear();
    forged.revision += 1;
    assert!(validate_lifecycle_mutation(&value, &[], &mutation(&value, forged.clone())).is_err());
    assert!(value
        .validate_checkpoint_capture_successor(&forged)
        .is_err());
}

#[test]
fn background_checkpoint_publishes_frozen_evidence_after_live_agent_advances() {
    let mut value = uploaded();
    let fence = claim(&mut value);
    let checkpoint = sealed(&value);
    let current = value.clone();
    value
        .publish_background_checkpoint(checkpoint.clone(), HOLDER, fence, NOW.into())
        .unwrap();
    let mut live = agent("agt_a", "conversation-a", 1000);
    live.conversation.active_turn = Some(999);
    let mutation = SandboxCheckpointMutation {
        guard: SandboxMutationGuard::capture(&current),
        agents: vec![],
        nonblocking: true,
        checkpoint,
        sandbox: value.clone(),
        appended_at: NOW.into(),
    };
    validate_checkpoint_mutation(&current, &[], &mutation).unwrap();
    assert!(validate_checkpoint_mutation(&current, &[(live.clone(), 1000)], &mutation).is_err());
    assert!(value.accepts_agent_and_workspace_admission());
    assert!(value.lifecycle.checkpoints.previous.is_none());
    let mut forged = mutation.clone();
    forged.nonblocking = false;
    assert!(validate_checkpoint_mutation(&current, &[(live, 1000)], &forged).is_err());
    assert!(validate_checkpoint_mutation(&current, &[], &forged).is_err());
    forged = mutation;
    forged.checkpoint.conversations[0].archive_sha256 = "d".repeat(64);
    assert!(validate_checkpoint_mutation(&current, &[], &forged).is_err());
    let fence = claim(&mut value);
    let current = value.clone();
    value
        .complete_background_checkpoint_cleanup(HOLDER, fence, NOW.into())
        .unwrap();
    validate_lifecycle_mutation(
        &current,
        &[],
        &super::tests::mutation(&current, value.clone()),
    )
    .unwrap();
    assert!(value.lifecycle.background_checkpoint.is_none());
    assert_eq!(value.next_checkpoint_epoch().unwrap(), 2);
}

#[test]
fn background_checkpoint_bare_nonblocking_flag_cannot_bypass_live_proof() {
    let current = active();
    let checkpoint = checkpoint(1, NOW);
    let mut next = current.clone();
    next.lifecycle
        .checkpoints
        .publish(checkpoint.clone())
        .unwrap();
    next.revision += 1;
    next.updated_at = NOW.into();
    next.validate().unwrap();
    let mutation = SandboxCheckpointMutation {
        guard: SandboxMutationGuard::capture(&current),
        agents: vec![],
        nonblocking: true,
        checkpoint,
        sandbox: next,
        appended_at: NOW.into(),
    };
    assert!(validate_checkpoint_mutation(&current, &[], &mutation).is_err());
}

#[test]
fn background_checkpoint_abandoned_epoch_is_never_reused_and_pause_supersedes_export() {
    let mut value = uploaded();
    let fence = claim(&mut value);
    let old_checkpoint = sealed(&value);
    let pause = lease(
        value.operation_lease(),
        "pause",
        MajorOpKind::PauseSandbox,
        NOW,
    );
    value.begin_pause(NOW.into(), None, pause).unwrap();
    assert!(value
        .publish_background_checkpoint(old_checkpoint, HOLDER, fence, NOW.into())
        .is_err());
    assert!(!capture(&value).source_is_current(&value));
    let mut progress = capture(&value).progress.clone();
    progress.cancelled = true;
    value
        .advance_background_checkpoint(progress, HOLDER, fence, NOW.into(), NOW.into())
        .unwrap();
    let fence = claim(&mut value);
    value
        .complete_background_checkpoint_cleanup(HOLDER, fence, NOW.into())
        .unwrap();
    assert!(value.lifecycle.background_checkpoint.is_none());
    assert!(value.lifecycle.checkpoints.latest.is_none());
    assert_eq!(value.next_checkpoint_epoch().unwrap(), 2);
}

#[test]
fn background_checkpoint_restart_preserves_snapshot_uid_and_rejects_expired_workers() {
    let mut value = active();
    begin(&mut value);
    let mut progress = capture(&value).progress.clone();
    progress.snapshot = Some(snapshot_observation(&value, false));
    advance(&mut value, progress.clone());
    let fence = claim(&mut value);
    let before = value.clone();
    assert!(value
        .advance_background_checkpoint(
            progress.clone(),
            HOLDER,
            fence,
            EXPIRES.into(),
            EXPIRES.into()
        )
        .is_err());
    assert_eq!(value, before);
    let mut stored = serde_json::to_value(&value).unwrap();
    let stored_work = &mut stored["lifecycle"]["background_checkpoint"]["work"];
    assert!(stored_work.get("step").is_none());
    stored_work["step"] = serde_json::json!({"kind": "provision_runtime"});
    assert!(serde_json::from_value::<Sandbox>(stored.clone()).is_err());
    stored["lifecycle"]["background_checkpoint"]["work"]["step"] =
        serde_json::json!({"kind": "run_lifecycle_operation"});
    let mut reopened: Sandbox = serde_json::from_value(stored).unwrap();
    assert_eq!(reopened, before);
    reopened
        .claim_background_checkpoint(
            "replacement-worker".into(),
            EXPIRES.into(),
            AFTER_EXPIRY.into(),
        )
        .unwrap();
    assert!(reopened
        .advance_background_checkpoint(
            progress.clone(),
            HOLDER,
            fence,
            EXPIRES.into(),
            EXPIRES.into()
        )
        .is_err());
    let fence = capture(&reopened).work.lease.as_ref().unwrap().fence;
    progress
        .snapshot
        .as_mut()
        .unwrap()
        .receipt
        .snapshot_generation = "replacement-uid".into();
    assert!(reopened
        .advance_background_checkpoint(
            progress,
            "replacement-worker",
            fence,
            EXPIRES.into(),
            EXPIRES.into()
        )
        .is_err());
    assert_eq!(
        capture(&reopened).progress.snapshot,
        capture(&before).progress.snapshot
    );
}

#[test]
fn background_checkpoint_rejects_unrelated_public_events() {
    let current = active();
    let mut next = current.clone();
    next.begin_background_checkpoint(plan(&current), NOW.into())
        .unwrap();
    let mut request = mutation(&current, next);
    validate_lifecycle_mutation(&current, &[], &request).unwrap();
    request
        .events
        .push(crate::sandbox::SandboxEventKind::Created);
    assert!(validate_lifecycle_mutation(&current, &[], &request).is_err());
}

#[test]
fn background_checkpoint_requires_receipts_and_cleanup_terminal_state() {
    let mut value = active();
    begin(&mut value);
    let fence = claim(&mut value);
    assert!(value
        .complete_background_checkpoint_cleanup(HOLDER, fence, NOW.into())
        .is_err());
    let mut progress = capture(&value).progress.clone();
    progress.published = true;
    assert!(value
        .advance_background_checkpoint(progress, HOLDER, fence, NOW.into(), NOW.into())
        .is_err());
    let mut erased = value.clone();
    erased.lifecycle.background_checkpoint = None;
    assert!(value
        .validate_checkpoint_capture_successor(&erased)
        .is_err());
    erased = value.clone();
    erased.lifecycle.checkpoint_epoch_high_water = 0;
    assert!(value
        .validate_checkpoint_capture_successor(&erased)
        .is_err());
}

#[test]
fn background_checkpoint_epoch_overflow_fails_without_mutation() {
    let mut value = active();
    value.lifecycle.checkpoint_epoch_high_water = u64::MAX;
    let before = value.clone();
    assert!(value.next_checkpoint_epoch().is_err());
    assert_eq!(value, before);
}

#[test]
fn retained_background_checkpoint_checks_each_original_progress_record() {
    let sandbox = uploaded();
    let original = capture(&sandbox);
    let invalid = SandboxModelError::invalid_value("sandbox.background_checkpoint");
    assert_eq!(original.validate(&sandbox), Ok(()));

    let mut wrong_snapshot = original.clone();
    wrong_snapshot
        .progress
        .snapshot
        .as_mut()
        .unwrap()
        .receipt
        .snapshot_generation
        .clear();
    assert_eq!(wrong_snapshot.validate(&sandbox), Err(invalid.clone()));

    let mut wrong_view = original.clone();
    wrong_view
        .progress
        .job
        .as_mut()
        .unwrap()
        .view
        .receipt
        .volume_generation
        .push_str("-other");
    assert_eq!(wrong_view.validate(&sandbox), Err(invalid.clone()));

    let mut missing_volume = original.clone();
    missing_volume
        .progress
        .job
        .as_mut()
        .unwrap()
        .view
        .bound_volume = None;
    assert_eq!(missing_volume.validate(&sandbox), Err(invalid.clone()));

    for phase in [
        HomeSnapshotExportJobPhase::Pending,
        HomeSnapshotExportJobPhase::Exporting,
        HomeSnapshotExportJobPhase::Failed,
    ] {
        let mut not_ready = original.clone();
        not_ready.progress.job.as_mut().unwrap().phase = phase;
        assert_eq!(not_ready.validate(&sandbox), Err(invalid.clone()));
        not_ready.progress.uploaded = None;
        not_ready.progress.job.as_mut().unwrap().view.bound_volume = None;
        assert_eq!(not_ready.validate(&sandbox), Ok(()));
    }

    let mut wrong_upload = original.clone();
    wrong_upload
        .progress
        .uploaded
        .as_mut()
        .unwrap()
        .conversations[0]
        .identity
        .conversation_id
        .push_str("-other");
    assert_eq!(wrong_upload.validate(&sandbox), Err(invalid.clone()));

    let mut missing_upload = original.clone();
    missing_upload.progress.uploaded = None;
    assert_eq!(missing_upload.validate(&sandbox), Ok(()));
    missing_upload.progress.published = true;
    assert_eq!(missing_upload.validate(&sandbox), Err(invalid));
}
