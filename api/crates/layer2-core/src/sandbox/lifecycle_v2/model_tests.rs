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
        (ReviveSandbox, "revive_sandbox", 90),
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
        "pending_followup_update": "image-b",
        "owner_slot_released": false,
    });
    let sandbox = from_value::<SandboxLifecycle>(document.clone()).unwrap();
    let lease = sandbox.op_lease.as_ref().unwrap();
    assert_eq!(lease.op_fence, 7);
    assert_eq!(lease.phase, OpExecPhase::FencingRollback);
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
    assert_eq!(next.deadline_at_ms, 135_000);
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
fn custody_transfer_keeps_the_original_deadline_fence_and_phase() {
    let mut operation = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member-a".into(),
        20_000,
    )
    .unwrap();
    operation.phase = OpExecPhase::FencingRollback;
    let renewed = operation.with_custody("member-a".into(), 45_000).unwrap();
    let taken_over = renewed.with_custody("member-b".into(), 51_000).unwrap();
    assert_eq!(taken_over.lease_until_ms, 56_000);
    assert_eq!(taken_over.owner_member, "member-b");
    assert_eq!(taken_over.deadline_at_ms, 50_000);
    assert_eq!(
        taken_over,
        ActiveOpLease {
            owner_member: "member-b".into(),
            lease_until_ms: 56_000,
            ..operation
        }
    );
}

#[test]
fn invalid_successor_or_renewal_never_wraps_fence_or_clocks() {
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
    }
    assert!(ActiveOpLease::successor(
        None,
        "pause".into(),
        PauseSandbox,
        "a".into(),
        i64::MAX - 5000
    )
    .is_none());
    assert!(previous.with_custody("b".into(), i64::MAX).is_none());
    assert!(previous.with_custody(String::new(), 0).is_none());
}
