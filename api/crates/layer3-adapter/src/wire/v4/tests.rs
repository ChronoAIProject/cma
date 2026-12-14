use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::*;

const FENCE: u64 = u64::MAX;
const OP: &str = "0000000000000000000000000000000000000000000000000000000000000001";

fn assert_shape<T: DeserializeOwned + Serialize>(value: Value) {
    let decoded: T = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);
}

fn assert_request<T: DeserializeOwned + Serialize>(request: Value) {
    assert_shape::<T>(json!({"authority_fence": FENCE, "request": request}));

    let mut missing_id = request.clone();
    assert_eq!(
        missing_id.as_object_mut().unwrap().remove("rt_op_id"),
        Some(json!(OP))
    );
    assert!(
        serde_json::from_value::<T>(json!({"authority_fence": FENCE, "request": missing_id}))
            .is_err()
    );
    assert!(serde_json::from_value::<T>(json!({"request": request})).is_err());
}

fn assert_receipt<T: DeserializeOwned + Serialize>(receipt: Value) {
    assert_shape::<T>(json!({"authority_fence": FENCE, "receipt": receipt}));
}

#[test]
fn stale_turn_stop_requires_its_admitted_operation_key() {
    let target = json!({
        "sandbox_id": "sandbox", "slot": "agent", "runtime": "runtime",
        "runtime_boot": "b".repeat(32), "runtime_generation": 1,
        "conversation_id": "conversation", "conversation_generation": 1,
        "command_id": "accepted-command", "operation_sequence": 2, "turn_sequence": 3,
        "writer_epoch": 4, "stream_id": null
    });
    assert_shape::<StaleTurnStopRequest>(json!({"rt_op_id": OP, "target": target}));
    assert!(serde_json::from_value::<StaleTurnStopRequest>(json!({"target": target})).is_err());
}

fn credential() -> Value {
    json!({"value": "fixture-only", "custody_generation": 4})
}

#[test]
fn github_public_only_changes_new_credential_identity_and_preserves_legacy_bytes() {
    let old_wire = credential();
    let old: CredentialPlan = serde_json::from_value(old_wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(&old).unwrap(), old_wire);
    assert_eq!(
        serde_json::to_vec(&old.receipt_identity()).unwrap(),
        b"[4,null]"
    );

    let mut negotiated = old.clone();
    negotiated.github_public_only = true;
    assert_ne!(negotiated, old);
    let wire = serde_json::to_value(&negotiated).unwrap();
    assert_eq!(wire["github_public_only"], true);
    assert_eq!(
        serde_json::from_value::<CredentialPlan>(wire).unwrap(),
        negotiated
    );
    assert_eq!(
        serde_json::to_vec(&negotiated.receipt_identity()).unwrap(),
        b"[4,null,true]",
    );
}

fn commands() -> Value {
    json!({
        "commands": ["true"], "timeout_s": 10, "total_timeout_s": 20, "output_limit": 256
    })
}

fn workspace() -> Value {
    json!({
        "workspace_id": "ws-1", "name": "repo",
        "source": {"type": "clone", "url": "https://example.test/repo", "reference": "main"},
        "clone_depth": 10
    })
}

fn published_workspace() -> Value {
    json!({
        "workspace_id": "ws-1", "name": "repo", "path": "/fixture/repo",
        "resolved_commit": "a".repeat(40)
    })
}

fn resources() -> Value {
    json!({
        "agent_id": "agent-1", "worktree": {"workspace": "repo", "name": "branch-1"},
        "base": "main",
        "files": [{"path": "AGENTS.md", "bytes": [97]}],
        "symlinks": [],
        "skills": [{
            "id": "review", "archive_sha256": "b".repeat(64),
            "source_url": "https://example.test/skill.tgz"
        }]
    })
}

fn prepared_resources() -> Value {
    json!({
        "agent_id": "agent-1", "worktree_path": "/fixture/repo/branch-1",
        "branch": "branch-1", "base_commit": "a".repeat(40), "home": "/fixture/agent-1"
    })
}

fn launch() -> Value {
    json!({"program": "fixture-bridge", "args": ["serve"], "env": {"FIXTURE": "example"}})
}

fn reopen() -> Value {
    json!({
        "agent_id": "agent-1", "conversation_id": "conversation-1",
        "cwd": "/fixture/repo/branch-1", "home": "/fixture/agent-1", "launch": launch()
    })
}

#[test]
fn chapter_three_posts_have_distinct_routes() {
    assert_eq!(
        [
            BOOTSTRAP_RUNTIME_PATH,
            INITIALIZE_WORKSPACE_PATH,
            REMOVE_WORKSPACE_PATH,
            OPEN_AGENT_COMPLETE_PATH,
            PURGE_AGENT_SLOT_PATH,
            RESTORE_AND_REOPEN_BATCH_PATH,
        ],
        [
            "/runtime/bootstrap",
            "/runtime/workspaces/initialize",
            "/runtime/workspaces/remove",
            "/runtime/agents/open-complete",
            "/runtime/agents/{slot}/purge",
            "/runtime/restore-reopen-batch",
        ]
    );
}

#[test]
fn bootstrap_preserves_credential_install_and_default_workspace() {
    let request = json!({
        "rt_op_id": OP, "credential": credential(), "install": commands(),
        "default_workspace": workspace()
    });
    assert_request::<BootstrapRuntimeRequest>(request.clone());
    assert_receipt::<BootstrapRuntimeResponse>(json!({
        "rt_op_id": OP, "default_workspace": published_workspace(), "install_commands": []
    }));

    let request = BootstrapRuntimeRequest::new(FENCE, serde_json::from_value(request).unwrap());
    let debug = format!("{request:?}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains("fixture-only"));
    assert!(!debug.contains("\"true\""));
}

#[test]
fn prepared_bootstrap_carries_only_installation_and_its_durable_receipt() {
    assert_eq!(
        BOOTSTRAP_PREPARED_RUNTIME_PATH,
        "/runtime/bootstrap/prepared"
    );
    let request = json!({"rt_op_id": OP, "install": commands()});
    assert_request::<BootstrapPreparedRuntimeRequest>(request.clone());
    assert_receipt::<BootstrapPreparedRuntimeResponse>(json!({
        "rt_op_id": OP, "install_request_sha256": "a".repeat(64), "install_commands": []
    }));

    for (field, value) in [
        ("credential", credential()),
        ("default_workspace", workspace()),
    ] {
        let mut invalid = request.clone();
        invalid[field] = value;
        assert!(
            serde_json::from_value::<BootstrapPreparedRuntimeRequest>(json!({
                "authority_fence": FENCE, "request": invalid
            }))
            .is_err()
        );
    }
}

#[test]
fn workspace_posts_preserve_setup_publication_and_removal_scope() {
    assert_request::<InitializeWorkspaceRequest>(json!({
        "rt_op_id": OP, "workspace": workspace(), "setup": commands()
    }));
    assert_receipt::<InitializeWorkspaceResponse>(json!({
        "rt_op_id": OP, "workspace": published_workspace(), "setup_commands": []
    }));
    assert_shape::<InitializeWorkspaceFailureResponse>(json!({
        "code": "workspace_initialize_discarded",
        "rt_op_id": OP, "workspace_id": "ws-1", "name": "repo", "authority_fence": FENCE,
        "reason": "workspace setup failed"
    }));
    assert_request::<RemoveWorkspaceRequest>(json!({
        "rt_op_id": OP, "workspace_id": "ws-1", "name": "repo", "agent_slots": ["agent-1"]
    }));
    assert_receipt::<RemoveWorkspaceResponse>(json!({"rt_op_id": OP, "workspace_id": "ws-1"}));
}

#[test]
fn initialize_checkpoint_pins_all_three_stage_values() {
    for (stage, expected) in [
        (InitializeWorkspaceStage::Cloned, "cloned"),
        (InitializeWorkspaceStage::SetupDone, "setup_done"),
        (InitializeWorkspaceStage::Published, "published"),
    ] {
        assert_eq!(serde_json::to_value(stage).unwrap(), json!(expected));
        assert_shape::<InitializeWorkspaceCheckpoint>(json!({
            "rt_op_id": OP, "stage": expected, "resolved_commit": "a".repeat(40)
        }));
    }
    assert!(serde_json::from_value::<InitializeWorkspaceStage>(json!("prepared")).is_err());
}

#[test]
fn open_complete_requires_a_conversation_and_purge_names_the_slot() {
    assert_request::<OpenAgentCompleteRequest>(json!({
        "rt_op_id": OP, "resources": resources(), "launch": launch()
    }));
    assert_receipt::<OpenAgentCompleteResponse>(json!({
        "rt_op_id": OP, "resources": prepared_resources(), "conversation_id": "conversation-1"
    }));
    assert!(serde_json::from_value::<OpenAgentCompleteReceipt>(json!({
        "rt_op_id": OP, "resources": prepared_resources()
    }))
    .is_err());
    assert_request::<PurgeAgentSlotRequest>(json!({
        "rt_op_id": OP, "slot": "agent-1", "worktree": {"workspace": "repo", "name": "branch-1"}
    }));
    assert_request::<PurgeAgentSlotRequest>(json!({"rt_op_id": OP, "slot": "agent-1"}));
    assert_receipt::<PurgeAgentSlotResponse>(json!({"rt_op_id": OP, "slot": "agent-1"}));
}

#[test]
fn restore_batch_carries_tombstones_and_independent_tagged_outcomes() {
    let mut broken = reopen();
    broken["agent_id"] = json!("agent-2");
    broken["conversation_id"] = json!("conversation-2");
    let tombstone = json!({
        "home_identity": "retained-home-1",
        "incarnation_id": "retired-workspace-1",
        "path": "/fixture/old-repo"
    });
    assert_request::<RestoreAndReopenBatchRequest>(json!({
        "rt_op_id": OP, "credential": credential(),
        "pending_dir_tombstones": [tombstone],
        "agents": [reopen(), broken]
    }));
    for field in ["home_identity", "incarnation_id", "path"] {
        let mut incomplete = tombstone.clone();
        incomplete.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<RetainedDirectoryTombstone>(incomplete).is_err());
    }
    assert!(
        serde_json::from_value::<RetainedDirectoryTombstone>(json!("/fixture/old-repo")).is_err()
    );
    assert_receipt::<RestoreAndReopenBatchResponse>(json!({
        "rt_op_id": OP,
        "agents": [
            {"type": "reopened", "agent_id": "agent-1", "conversation_id": "conversation-1"},
            {"type": "agent_fault", "agent_id": "agent-2", "code": "load_failed",
             "detail": "invalid conversation history"}
        ]
    }));
    for malformed in [
        json!({"agent_id": "agent-1", "conversation_id": "conversation-1"}),
        json!({"type": "reopened", "agent_id": "agent-1", "code": "load_failed"}),
        json!({"type": "agent_fault", "agent_id": "agent-2", "conversation_id": "conversation-1",
               "code": "load_failed", "detail": "invalid conversation history"}),
    ] {
        assert!(serde_json::from_value::<AgentReopenOutcome>(malformed).is_err());
    }
}

#[test]
fn retired_workspace_and_agent_resource_tags_are_unknown_to_legacy_wire() {
    use crate::wire::{RequestFrame, ResponseFrame, WireOperation};

    for tag in [
        "workspace_removal_support",
        "reconcile_workspace_removal",
        "prepare_agent_resources",
    ] {
        let frame = json!({"t": tag});
        let expected = format!("unknown variant `{tag}`");
        let request = serde_json::from_value::<RequestFrame>(frame.clone()).unwrap_err();
        let response = serde_json::from_value::<ResponseFrame>(frame).unwrap_err();
        let operation = serde_json::from_value::<WireOperation>(json!(tag)).unwrap_err();
        for error in [request, response, operation] {
            assert!(error.to_string().starts_with(&expected), "{error}");
        }
    }
}

#[test]
fn fast_prepare_and_restart_use_the_same_envelope() {
    let prepared = json!({
        "rt_op_id": OP, "credential": credential(), "resources": resources(),
        "conversation_id": "conversation-1", "launch": launch()
    });
    assert_request::<PrepareAgentResourcesRequest>(prepared.clone());
    assert_shape::<ControlRequest>(json!({
        "t": "prepare_agent_resources_v4",
        "d": {"authority_fence": FENCE, "request": prepared}
    }));
    let mut prepare_receipt = json!({
        "rt_op_id": OP, "resources": prepared_resources(), "conversation_id": "conversation-1",
        "output_stream_id": "12345678-1234-4234-8234-123456789abc"
    });
    assert_receipt::<PrepareAgentResourcesResponse>(prepare_receipt.clone());
    prepare_receipt
        .as_object_mut()
        .unwrap()
        .remove("output_stream_id");
    assert!(serde_json::from_value::<PrepareAgentResourcesReceipt>(prepare_receipt).is_err());
    assert_request::<RestartAgentRequest>(json!({"rt_op_id": OP, "agent": reopen()}));
    assert_receipt::<RestartAgentResponse>(json!({
        "rt_op_id": OP, "reopened": {"agent_id": "agent-1", "conversation_id": "conversation-1"}
    }));
    let mut missing_conversation = reopen();
    missing_conversation
        .as_object_mut()
        .unwrap()
        .remove("conversation_id");
    assert!(serde_json::from_value::<RestartAgentPayload>(json!({
        "rt_op_id": OP, "agent": missing_conversation
    }))
    .is_err());
}

#[test]
fn boxed_prepare_agent_resources_preserves_wire_bytes() {
    let request: PrepareAgentResourcesRequest = serde_json::from_value(json!({
        "authority_fence": FENCE,
        "request": {
            "rt_op_id": OP, "credential": credential(), "resources": resources(),
            "conversation_id": "conversation-1", "launch": launch()
        },
        "provenance": {
            "originating_fence": 4,
            "runtime": {
                "sandbox_id": "sandbox-1", "generation": 3,
                "home_identity": "a".repeat(43), "boot_id": "b".repeat(32)
            },
            "workspace_id": "workspace-1"
        }
    }))
    .unwrap();

    #[derive(Serialize)]
    struct UnboxedPrepare<'a> {
        t: &'static str,
        d: &'a PrepareAgentResourcesRequest,
    }

    let original = serde_json::to_vec(&UnboxedPrepare {
        t: "prepare_agent_resources_v4",
        d: &request,
    })
    .unwrap();
    let decoded: ControlRequest = serde_json::from_slice(&original).unwrap();
    assert_eq!(
        decoded,
        ControlRequest::PrepareAgentResources(Box::new(request))
    );
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), original);
}

#[test]
fn stale_fence_is_a_typed_conflict() {
    let refusal = json!({"code": "stale_fence", "current_fence": FENCE});
    assert_shape::<MutationRefusal>(refusal.clone());
    assert_eq!(
        serde_json::from_value::<MutationRefusal>(refusal).unwrap(),
        MutationRefusal::StaleFence {
            current_fence: FENCE
        }
    );
    assert!(serde_json::from_value::<MutationRefusal>(json!({"code": "stale_fence"})).is_err());
}

#[test]
fn stop_names_the_exact_receiver_and_preserves_its_origin_on_takeover() {
    let request = ControlRequest::StopAgent(FencedRequest::new_v4(
        9,
        StopAgentPayload {
            rt_op_id: OP.into(),
            slot: AgentSlot::new("agent-1"),
        },
        MutationProvenance {
            originating_fence: 4,
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox-1".into(),
                generation: 3,
                home_identity: "a".repeat(43),
                boot_id: "b".repeat(32),
            },
            workspace_id: Some("workspace-1".into()),
        },
    ));
    let encoded = json!({
        "t": "stop_agent",
        "d": {
            "authority_fence": 9,
            "request": { "rt_op_id": OP, "slot": "agent-1" },
            "provenance": {
                "originating_fence": 4,
                "runtime": {
                    "sandbox_id": "sandbox-1",
                    "generation": 3,
                    "home_identity": "a".repeat(43),
                    "boot_id": "b".repeat(32)
                },
                "workspace_id": "workspace-1"
            }
        }
    });
    assert_eq!(serde_json::to_value(request).unwrap(), encoded);
    let mut legacy = encoded.clone();
    legacy["d"]["restart_runtime"] = Value::Null;
    assert!(serde_json::from_value::<ControlRequest>(legacy).is_err());
    assert_shape::<ControlRequest>(encoded);
    assert_shape::<ControlResponse>(json!({
        "t": "stop_agent",
        "d": {
            "authority_fence": 9,
            "receipt": { "rt_op_id": OP, "slot": "agent-1", "live_processes": 0 }
        }
    }));
}
