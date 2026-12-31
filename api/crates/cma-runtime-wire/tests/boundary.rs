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

#[test]
fn snapshot_export_receipt_checks_bound_digest_finality_and_order() {
    use cma_runtime_wire::{
        checkpoint::{CheckpointReceipt, WriterState},
        home_snapshot_export::{
            HomeSnapshotConversationIdentity, HomeSnapshotExportAuthority,
            HomeSnapshotExportBinding, HomeSnapshotExportConversation, HomeSnapshotExportReceipt,
        },
        runtime_failure::WireValueError,
    };

    struct Request([HomeSnapshotConversationIdentity; 2], bool);
    impl HomeSnapshotExportAuthority for Request {
        type Error = WireValueError;

        fn export_binding(&self) -> Result<HomeSnapshotExportBinding<'_>, Self::Error> {
            if self.1 {
                return Err(WireValueError::Unavailable("fixture binding".into()));
            }
            Ok(HomeSnapshotExportBinding {
                request_sha256: "a".repeat(64),
                snapshot_epoch: 9,
                conversations: &self.0,
            })
        }
    }

    let mut request = Request(
        ["one", "two"].map(|id| HomeSnapshotConversationIdentity {
            agent_id: id.into(),
            conversation_id: format!("session-{id}"),
        }),
        false,
    );
    let archive_digest = "b".repeat(64);
    let valid = HomeSnapshotExportReceipt {
        request_sha256: "a".repeat(64),
        checkpoint: CheckpointReceipt {
            epoch: 9,
            object_reference: format!("home-{archive_digest}.cma"),
            sha256: archive_digest,
            writers: WriterState::Resumed,
        },
        archive_bytes: 17 * 1024 * 1024 * 1024,
        conversations: request
            .0
            .iter()
            .cloned()
            .map(|identity| HomeSnapshotExportConversation {
                identity,
                archive_sha256: "c".repeat(64),
            })
            .collect(),
    };
    assert_eq!(valid.validate_for(&request), Ok(()));
    let refusal =
        WireValueError::Rejected("snapshot export authority or receipt is inconsistent".into());
    let changes: [fn(&mut HomeSnapshotExportReceipt); 14] = [
        |receipt| receipt.request_sha256.replace_range(0..1, "d"),
        |receipt| receipt.checkpoint.epoch = 10,
        |receipt| receipt.checkpoint.writers = WriterState::Held,
        |receipt| receipt.checkpoint.object_reference.push('x'),
        |receipt| {
            let reference = &mut receipt.checkpoint.object_reference;
            reference.replace_range((reference.len() - 1).., "x");
        },
        |receipt| receipt.checkpoint.sha256.make_ascii_uppercase(),
        |receipt| receipt.archive_bytes = 0,
        |receipt| receipt.archive_bytes += 1,
        |receipt| receipt.conversations.swap(0, 1),
        |receipt| receipt.conversations[1].identity.agent_id.push('x'),
        |receipt| receipt.conversations[1].identity.conversation_id.push('x'),
        |receipt| receipt.conversations.truncate(1),
        |receipt| receipt.conversations[1].archive_sha256.make_ascii_uppercase(),
        |receipt| {
            receipt.conversations[0]
                .archive_sha256
                .pop()
                .map(drop)
                .unwrap()
        },
    ];
    for change in changes {
        let mut receipt = valid.clone();
        change(&mut receipt);
        assert_eq!(receipt.validate_for(&request), Err(refusal.clone()));
    }
    request.1 = true;
    assert_eq!(
        valid.validate_for(&request),
        Err(WireValueError::Unavailable("fixture binding".into()))
    );
}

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

#[path = "boundary/sandbox_receiver_lease.rs"]
mod sandbox_receiver_lease;
