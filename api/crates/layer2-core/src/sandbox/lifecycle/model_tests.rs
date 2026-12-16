use std::time::Duration;

use serde_json::{from_value, json, to_value};

use super::*;

macro_rules! status_contract {
    ($test:ident, $status:ident, $terminal:ident; $($variant:ident => $wire:literal),+ $(,)?) => {
        #[test]
        fn $test() {
            $(
                let status = $status::$variant;
                assert_eq!(status.as_str(), $wire);
                assert_eq!(to_value(status).unwrap(), json!($wire));
                assert_eq!(from_value::<$status>(json!($wire)).unwrap(), status);
                assert_eq!(status.is_terminal(), status == $status::$terminal);
            )+
        }
    };
}

status_contract!(sandbox_status_contract, SandboxStatus, Retired;
    Provisioning => "provisioning",
    Active => "active",
    Pausing => "pausing",
    Paused => "paused",
    Reviving => "reviving",
    Rotating => "rotating",
    Retiring => "retiring",
    Failed => "failed",
    Retired => "retired",
);

status_contract!(workspace_status_contract, WorkspaceStatus, Removed;
    Preparing => "preparing",
    Ready => "ready",
    Removing => "removing",
    Failed => "failed",
    Removed => "removed",
);

status_contract!(agent_status_contract, AgentStatus, Deleted;
    Starting => "starting",
    Ready => "ready",
    Working => "working",
    WaitingApproval => "waiting_approval",
    Paused => "paused",
    Stopping => "stopping",
    Stopped => "stopped",
    Restarting => "restarting",
    Deleting => "deleting",
    Failed => "failed",
    Deleted => "deleted",
);

#[test]
fn guarded_write_exclusions_match_terminal_statuses() {
    assert_eq!(TERMINAL_STATUS_NAMES, ["retired", "deleted", "removed"]);
}

#[test]
fn rejects_statuses_from_other_models() {
    assert!(from_value::<SandboxStatus>(json!("installing")).is_err());
    assert!(from_value::<SandboxStatus>(json!("credential_rotating")).is_err());
    assert!(from_value::<WorkspaceStatus>(json!("deleted")).is_err());
    assert!(from_value::<AgentStatus>(json!("removed")).is_err());
}

#[test]
fn revival_keeps_the_pod_start_budget_across_handoff() {
    use MajorOpKind::*;

    // Cold placement, attachment and image download can outlast the former cap.
    let admitted = 1_000_000;
    let revive = ActiveOpLease::successor(
        None,
        "resume".into(),
        ReviveSandbox,
        "first".into(),
        admitted,
    )
    .unwrap();
    let ready = admitted + 410_000;
    let current = revive.take_over("second".into(), ready).unwrap();
    assert!(current.deadline_at_ms > ready + 60_000);
    assert_eq!(current.deadline_at_ms, admitted + 480_000);
    assert_eq!(current.op_id, revive.op_id);
    assert_eq!(current.originating_fence(), revive.originating_fence());

    // An older worker's persisted deadline still governs rollback.
    let mut persisted = to_value(&revive).unwrap();
    for old_budget in [90_000, 120_000, 240_000] {
        persisted["deadline_at_ms"] = json!(admitted + old_budget);
        let previous: ActiveOpLease = from_value(persisted.clone()).unwrap();
        let takeover = previous.take_over("second".into(), ready).unwrap();
        assert_eq!(takeover.deadline_at_ms, previous.deadline_at_ms);
        assert!(takeover.deadline_at_ms < ready);
        assert_eq!(takeover.originating_fence(), previous.originating_fence());
    }
}

#[test]
fn operation_deadlines_and_serialized_names_are_stable() {
    use MajorOpKind::*;

    for (kind, name, seconds) in [
        (ClaimPreparedSandbox, "claim_prepared_sandbox", 30),
        (ProvisionSandbox, "provision_sandbox", 120),
        (CreateWorkspace, "create_workspace", 180),
        (RemoveWorkspace, "remove_workspace", 180),
        (StartAgent, "start_agent", 60),
        (Turn, "turn", 5),
        (StopAgent, "stop_agent", 45),
        (RestartAgent, "restart_agent", 45),
        (DeleteAgent, "delete_agent", 45),
        (PauseSandbox, "pause_sandbox", 30),
        (ReviveSandbox, "revive_sandbox", 480),
        (UpdateSandboxImage, "update_sandbox_image", 120),
        (RetireSandbox, "retire_sandbox", 30),
    ] {
        assert_eq!(kind.hard_deadline(), Duration::from_secs(seconds));
        assert_eq!(to_value(kind).unwrap(), json!(name));
        assert_eq!(from_value::<MajorOpKind>(json!(name)).unwrap(), kind);
    }
    assert_eq!(ActiveOpLease::LEASE_DURATION, Duration::from_secs(5));
}

#[test]
fn sandbox_lifecycle_round_trips_fenced_recovery_metadata() {
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let document = json!({
        "status": "reviving",
        "op_lease": {
            "op_id": "operation-7",
            "op_kind": "revive_sandbox",
            "op_fence": 7,
            "owner_member": "member-a",
            "lease_until_ms": 15_000,
            "deadline_at_ms": 100_000,
            "phase": "fencing_rollback",
        },
        "rollback_image": "image-a",
        "pending_dir_tombstones": ["workspaces/previous"],
        "pending_followup_update": target,
        "owner_slot_released": false,
    });
    let sandbox = from_value::<SandboxLifecycle>(document.clone()).unwrap();
    let lease = sandbox.op_lease.as_ref().unwrap();
    assert_eq!(lease.op_fence, 7);
    assert_eq!(lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        sandbox
            .pending_followup_update
            .as_ref()
            .map(super::PendingFollowupUpdate::as_str),
        Some(target.as_str())
    );
    assert_eq!(to_value(sandbox).unwrap(), document);
    assert_eq!(
        to_value(OpExecPhase::Executing).unwrap(),
        json!("executing")
    );
}

#[test]
fn record_without_a_lease_defaults_absent_metadata() {
    let sandbox = from_value::<SandboxLifecycle>(json!({ "status": "paused" })).unwrap();
    assert!(sandbox.op_lease.is_none());
    assert!(sandbox.rollback_image.is_none());
    assert!(sandbox.pending_dir_tombstones.is_empty());
    assert!(sandbox.pending_followup_update.is_none());
    assert!(!sandbox.owner_slot_released);
    assert_eq!(
        to_value(sandbox).unwrap(),
        json!({ "status": "paused", "owner_slot_released": false })
    );
}

#[test]
fn settled_status_preserves_the_last_lease_fence() {
    let document = json!({
        "status": "paused",
        "op_lease": {
            "op_id": "operation-8",
            "op_kind": "pause_sandbox",
            "op_fence": 8,
            "owner_member": "member-b",
            "lease_until_ms": 15_000,
            "deadline_at_ms": 40_000,
            "phase": "executing",
        },
        "owner_slot_released": false,
    });
    let sandbox = from_value::<SandboxLifecycle>(document.clone()).unwrap();
    assert_eq!(sandbox.status, SandboxStatus::Paused);
    assert_eq!(to_value(sandbox).unwrap(), document);
}

#[test]
fn successor_advances_the_last_fence_and_starts_a_new_budget() {
    use MajorOpKind::{PauseSandbox, ReviveSandbox};
    let first =
        ActiveOpLease::successor(None, "pause".into(), PauseSandbox, "a".into(), 10_000).unwrap();
    let next = ActiveOpLease::successor(
        Some(&first),
        "revive".into(),
        ReviveSandbox,
        "b".into(),
        45_000,
    )
    .unwrap();
    assert_eq!(first.op_fence, 1);
    assert_eq!(next.op_fence, 2);
    assert_eq!(next.lease_until_ms, 50_000);
    assert_eq!(next.deadline_at_ms, 525_000);
    assert_eq!(next.phase, OpExecPhase::Executing);
    assert!(ActiveOpLease::successor(
        Some(&first),
        "pause".into(),
        PauseSandbox,
        "a".into(),
        45_000,
    )
    .is_none());
}

#[test]
fn incumbent_renewal_keeps_the_original_fence_and_budget() {
    let mut operation = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member-a".into(),
        20_000,
    )
    .unwrap();
    operation.phase = OpExecPhase::FencingRollback;
    let renewed = operation.renew(23_000).unwrap();
    let mut expected = operation.clone();
    expected.lease_until_ms = 28_000;
    assert_eq!(renewed, expected);
    assert!(operation.renew(19_000).is_none());
    assert!(operation.renew(25_000).is_none());

    assert!(operation.renews(&operation));
    assert!(renewed.renews(&operation));
    assert!(
        !operation.renews(&renewed),
        "an expiry never moves backward"
    );
    let moved = operation.take_over("member-b".into(), 26_000).unwrap();
    assert!(!moved.renews(&operation), "takeover advances the fence");
    let mut other = renewed.clone();
    other.phase = OpExecPhase::Executing;
    assert!(!other.renews(&operation));
    other = renewed.clone();
    other.deadline_at_ms += 1;
    assert!(!other.renews(&operation));
}

#[test]
fn takeover_advances_each_write_fence_and_keeps_issued_effect_keys() {
    let mut original = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member-a".into(),
        20_000,
    )
    .unwrap();
    original.phase = OpExecPhase::FencingRollback;
    assert_eq!(original.originating_fence(), 1);
    let original_keys = original.effect_keys("sandbox-a");
    let first = original.take_over("member-b".into(), 51_000).unwrap();
    assert_eq!(first.op_fence, 2);
    assert_eq!(first.owner_member, "member-b");
    assert_eq!(first.lease_until_ms, 56_000);
    assert_eq!(first.deadline_at_ms, 50_000);
    assert_eq!(first.effect_keys("sandbox-a"), original_keys);

    let persisted = to_value(&first).unwrap();
    assert_eq!(persisted["admitted_fence"], 1);
    let restored = from_value::<ActiveOpLease>(persisted).unwrap();
    assert_eq!(restored, first);
    let second = restored.take_over("member-c".into(), 57_000).unwrap();
    assert_eq!(second.op_fence, 3);
    assert_eq!(second.originating_fence(), 1);
    assert_eq!(second.op_id, original.op_id);
    assert_eq!(second.op_kind, original.op_kind);
    assert_eq!(second.phase, original.phase);
    assert_eq!(second.deadline_at_ms, original.deadline_at_ms);
    assert_eq!(second.effect_keys("sandbox-a"), original_keys);
    assert_eq!(second.renew(58_000).unwrap().op_fence, 3);

    let next = ActiveOpLease::successor(
        Some(&second),
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member-c".into(),
        70_000,
    )
    .unwrap();
    assert_eq!(next.op_fence, 4);
    assert_eq!(next.originating_fence(), 4);
    assert_eq!(
        next.effect_keys("sandbox-a"),
        crate::operation_keys::DeterministicKeyTree::new("sandbox-a", "revive", 4)
    );
    assert!(to_value(next).unwrap().get("admitted_fence").is_none());
}

#[test]
fn standalone_retry_reacquires_expired_custody_within_the_original_budget() {
    let original = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "standalone".into(),
        20_000,
    )
    .unwrap();
    assert!(original.reacquire_expired(24_999).is_none());
    assert!(original.renew(25_000).is_none());
    let at_expiry = original.reacquire_expired(25_000).unwrap();
    assert_eq!(at_expiry.lease_until_ms, 30_000);

    let retry = original.reacquire_expired(27_000).unwrap();
    assert_eq!(retry.owner_member, original.owner_member);
    assert_eq!(retry.op_id, original.op_id);
    assert_eq!(retry.op_kind, original.op_kind);
    assert_eq!(retry.op_fence, original.op_fence + 1);
    assert_eq!(retry.lease_until_ms, 32_000);
    assert_eq!(retry.deadline_at_ms, 50_000);
    assert_eq!(retry.phase, original.phase);
    assert_eq!(
        retry.effect_keys("sandbox-a"),
        original.effect_keys("sandbox-a")
    );

    let persisted = from_value::<ActiveOpLease>(to_value(&retry).unwrap()).unwrap();
    let mut rollback = persisted;
    rollback.phase = OpExecPhase::FencingRollback;
    let cleanup = rollback.reacquire_expired(52_000).unwrap();
    assert_eq!(cleanup.op_fence, retry.op_fence + 1);
    assert_eq!(cleanup.deadline_at_ms, retry.deadline_at_ms);
    assert_eq!(cleanup.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        cleanup.effect_keys("sandbox-a"),
        original.effect_keys("sandbox-a")
    );
}

#[test]
fn lease_changes_reject_fence_and_clock_overflow() {
    use MajorOpKind::PauseSandbox;
    let mut previous =
        ActiveOpLease::successor(None, "pause".into(), PauseSandbox, "a".into(), 0).unwrap();
    for max_fence in [i64::MAX as u64, u64::MAX] {
        previous.op_fence = max_fence;
        assert!(ActiveOpLease::successor(
            Some(&previous),
            "next".into(),
            PauseSandbox,
            "a".into(),
            1
        )
        .is_none());
        assert!(previous.take_over("b".into(), 1).is_none());
        assert!(previous
            .reacquire_expired(previous.lease_until_ms)
            .is_none());
    }
    assert!(ActiveOpLease::successor(
        None,
        "pause".into(),
        PauseSandbox,
        "a".into(),
        i64::MAX - 5000
    )
    .is_none());
    previous.op_fence = 1;
    previous.lease_until_ms = i64::MAX;
    assert!(previous.renew(i64::MAX - 1).is_none());
    assert!(previous.take_over("b".into(), i64::MAX).is_none());
    assert!(previous.reacquire_expired(i64::MAX).is_none());
    assert!(previous.take_over(String::new(), 0).is_none());
    assert!(previous.take_over("a".into(), 0).is_none());
}

#[test]
fn sandbox_hydrates_the_followup_digest_without_duplication_or_partial_mutation() {
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    let before = to_value(&sandbox).unwrap();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    sandbox
        .hydrate_pending_followup_update(Some(target.clone()))
        .unwrap();
    assert_eq!(sandbox.pending_followup_update(), Some(target.as_str()));
    assert_eq!(to_value(&sandbox).unwrap(), before);
    assert!(sandbox
        .hydrate_pending_followup_update(Some("registry.example/runtime:latest".into()))
        .is_err());
    assert_eq!(sandbox.pending_followup_update(), Some(target.as_str()));
    sandbox.hydrate_pending_followup_update(None).unwrap();
    assert!(sandbox.pending_followup_update().is_none());
}

#[test]
fn sandbox_lease_read_preserves_the_original_operation_id_after_takeover() {
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    let embedded = to_value(&sandbox).unwrap();
    let admitted = ActiveOpLease::successor(
        None,
        "operation-7".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        20_000,
    )
    .unwrap();
    let claimed = admitted.take_over("member-b".into(), 25_000).unwrap();
    sandbox.hydrate_operation_lease(Some(claimed.clone()));
    assert_eq!(sandbox.operation_lease(), Some(&claimed));
    assert_eq!(sandbox.operation_lease().unwrap().op_id, admitted.op_id);
    assert_eq!(
        sandbox.operation_lease().unwrap().originating_fence(),
        admitted.op_fence
    );
    assert_eq!(to_value(&sandbox).unwrap(), embedded);
}
