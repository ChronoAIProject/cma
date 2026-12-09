use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::*;

#[test]
fn revive_lease_has_only_execution_and_fenced_rollback_on_the_wire() {
    let admitted = ActiveOpLease::successor(
        None,
        "revive-sandbox".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        20_000,
    )
    .unwrap();
    let mut rollback = admitted.clone();
    rollback.phase = OpExecPhase::FencingRollback;

    for (lease, phase) in [(admitted, "executing"), (rollback, "fencing_rollback")] {
        let wire = serde_json::to_value(&lease).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "op_id": "revive-sandbox",
                "op_kind": "revive_sandbox",
                "op_fence": 1,
                "owner_member": "member-a",
                "lease_until_ms": 25_000,
                "deadline_at_ms": 110_000,
                "phase": phase,
            })
        );
        assert_eq!(
            serde_json::from_value::<ActiveOpLease>(wire).unwrap(),
            lease
        );
    }
    assert!(serde_json::from_value::<OpExecPhase>(serde_json::json!("install")).is_err());
}

#[test]
fn every_required_entry_point_has_a_stable_revive_cause() {
    let causes = [
        SandboxReviveCause::AgentMessage,
        SandboxReviveCause::WorkspaceCreation,
        SandboxReviveCause::AgentCreation,
        SandboxReviveCause::ExplicitRequest,
        SandboxReviveCause::TriggerLaunch,
        SandboxReviveCause::ImageDrift,
        SandboxReviveCause::RuntimeLost,
    ];
    assert_eq!(
        serde_json::to_value(causes).unwrap(),
        serde_json::json!([
            "agent_message",
            "workspace_creation",
            "agent_creation",
            "explicit_request",
            "trigger_launch",
            "image_drift",
            "runtime_lost"
        ])
    );
}

#[test]
fn revive_failure_classes_preserve_stable_codes_and_diagnostic_detail() {
    for (class, code, detail) in [
        (
            SandboxReviveFailureClass::RestoreFailed,
            "restore_failed",
            "retained home could not be restored",
        ),
        (
            SandboxReviveFailureClass::ProvisioningFailed,
            "provisioning_failed",
            "successor runtime could not be provisioned",
        ),
        (
            SandboxReviveFailureClass::RuntimeLost,
            "runtime_lost",
            "no complete checkpoint",
        ),
    ] {
        assert_eq!(class.as_str(), code);
        assert_eq!(
            class.typed_failure(detail),
            TypedFailure {
                class: code.into(),
                detail: detail.into(),
            }
        );
    }
}
