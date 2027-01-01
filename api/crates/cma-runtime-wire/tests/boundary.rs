#[path = "boundary/capacity.rs"]
mod capacity;
#[path = "boundary/native_claim.rs"]
mod native_claim;

#[path = "boundary/labels.rs"]
mod labels;

use cma_runtime_wire::runtime_failure::{
    NativeClaimGuardReason, RuntimeCapacityReason, RuntimeContractMismatch,
};

#[path = "boundary/scopes.rs"]
mod scopes;

#[test]
fn native_claim_readiness_keeps_all_exact_diagnostics() {
    use NativeClaimGuardReason::*;
    let cases: [(NativeClaimGuardReason, &str); 7] = [
        (
            Pending,
            "readiness deadline reached after a validated pending observation",
        ),
        (TimedOut, "readiness deadline reached"),
        (Unschedulable, "runtime pod is unschedulable"),
        (CrashLoop, "runtime container is in CrashLoopBackOff"),
        (ContainerBlocked, "runtime container cannot start"),
        (
            Restarting,
            "runtime container restarted during readiness observation",
        ),
        (
            Inactive,
            "runtime Pod or Sandbox is terminal or being removed",
        ),
    ];
    for (reason, expected) in cases {
        assert_eq!(reason.to_string(), expected);
    }
}

#[test]
fn capacity_reason_labels_are_exact() {
    use RuntimeCapacityReason::*;
    let reasons: [(RuntimeCapacityReason, &str); 4] = [
        (Exhausted, "exhausted"),
        (QueueFull, "queue_full"),
        (QueueTimedOut, "queue_timed_out"),
        (NativeHttpSessions, "native_http_sessions"),
    ];
    for (reason, label) in reasons {
        assert_eq!(reason.label(), label);
    }
}

#[test]
fn image_admission_error_keeps_exact_display() {
    let mismatch = RuntimeContractMismatch {
        image: "fixture-image".into(),
        expected: "4".into(),
        found: Some("3".into()),
    };
    assert_eq!(
        mismatch.to_string(),
        "runtime image fixture-image has contract label Some(\"3\"); expected exactly 4"
    );
    assert_eq!(
        RuntimeContractMismatch {
            found: None,
            ..mismatch
        }
        .to_string(),
        "runtime image fixture-image has contract label None; expected exactly 4"
    );
}

#[path = "boundary/browser_input.rs"]
mod browser_input;

#[path = "boundary/desktop_header.rs"]
mod desktop_header;

#[path = "boundary/ledger_hex.rs"]
mod ledger_hex;

#[path = "boundary/file_values.rs"]
mod file_values;

#[path = "boundary/provider_finality.rs"]
mod provider_finality;

#[path = "boundary/prompt_identity.rs"]
mod prompt_identity;

#[path = "boundary/skill_install_selection.rs"]
mod skill_install_selection;

#[path = "boundary/v4.rs"]
mod v4;

#[path = "boundary/receiver_lease.rs"]
mod receiver_lease;

#[path = "boundary/bounded_text.rs"]
mod bounded_text;

#[path = "boundary/receiver_authority.rs"]
mod receiver_authority;

#[path = "boundary/browser_command.rs"]
mod browser_command;

#[path = "boundary/wire_workspace.rs"]
mod wire_workspace;

#[path = "boundary/byte_sink.rs"]
mod byte_sink;

#[path = "boundary/agent_input.rs"]
mod agent_input;

#[path = "boundary/serde_diagnostics.rs"]
mod serde_diagnostics;

#[path = "boundary/relay.rs"]
mod relay;

#[path = "boundary/recovery.rs"]
mod recovery;

mod fenced_evidence;

#[test]
fn removal_payload_preserves_concrete_empty_slots_and_wire_shape() {
    use cma_runtime_wire::wire::v4::RemoveWorkspacePayload;
    use cma_runtime_wire::AgentSlot;

    let empty = RemoveWorkspacePayload {
        rt_op_id: "operation".into(),
        workspace_id: "workspace".into(),
        name: "project".into(),
        agent_slots: vec![],
    };
    let empty_json =
        r#"{"rt_op_id":"operation","workspace_id":"workspace","name":"project","agent_slots":[]}"#;
    assert_eq!(serde_json::to_string(&empty).unwrap(), empty_json);
    assert_eq!(
        format!("{empty:?}"),
        r#"RemoveWorkspacePayload { rt_op_id: "operation", workspace_id: "workspace", name: "project", agent_slots: [] }"#
    );

    let named = RemoveWorkspacePayload {
        agent_slots: vec![AgentSlot::new("agent")],
        ..empty.clone()
    };
    let named_json = r#"{"rt_op_id":"operation","workspace_id":"workspace","name":"project","agent_slots":["agent"]}"#;
    assert_eq!(serde_json::to_string(&named).unwrap(), named_json);
    assert_eq!(
        serde_json::from_str::<RemoveWorkspacePayload>(empty_json).unwrap(),
        empty
    );
    assert_eq!(
        serde_json::from_str::<RemoveWorkspacePayload>(named_json).unwrap(),
        named
    );
}

#[path = "boundary/sandbox_owner.rs"]
mod sandbox_owner;

#[path = "boundary/stale_turn_evidence.rs"]
mod stale_turn_evidence;

#[path = "boundary/startup_policy.rs"]
mod startup_policy;

#[path = "boundary/startup_access.rs"]
mod startup_access;

#[path = "boundary/stale_turn_match.rs"]
mod stale_turn_match;

#[path = "boundary/recovery_proof.rs"]
mod recovery_proof;
#[path = "boundary/wire_operation.rs"]
mod wire_operation;


#[path = "boundary/permission_state.rs"]
mod permission_state;

#[path = "boundary/network_policy.rs"]
mod network_policy;

#[path = "boundary/capabilities.rs"]
mod capabilities;

#[path = "boundary/snapshot_export_receipt.rs"]
mod snapshot_export_receipt;
#[path = "boundary/typed_snapshot_export.rs"]
mod typed_snapshot_export;

#[path = "boundary/sandbox_receiver_lease.rs"]
mod sandbox_receiver_lease;
