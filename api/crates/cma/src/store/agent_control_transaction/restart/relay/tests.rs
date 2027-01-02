use super::*;
use crate::store::agent_log_segments::mongo_tests::fixtures;
use layer2_core::sandbox::{
    store::{AgentRuntimeLineage, AgentStopReceipt},
    AgentStatus, WorktreeStatus,
};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, ReopenAgent, Reopened, RestartAgentPayload, RestartAgentReceipt,
    RestartAgentResponse, RuntimeIdentity,
};
use layer3_adapter::{AgentSlot, RuntimeOptions};

#[test]
fn relay_successor_refuses_a_different_slot_or_stop_identity() {
    let mut agent = fixtures::agent();
    let conversation = "retained-conversation";
    agent.conversation.conversation_id = Some(conversation.into());
    agent.conversation.runtime_generation = Some(1);
    agent.revision = 3;
    let stop_lease = ActiveOpLease::successor(
        None,
        "synthetic-stop".into(),
        MajorOpKind::StopAgent,
        "synthetic-member".into(),
        0,
    )
    .unwrap();
    let initial_restart = ActiveOpLease::successor(
        Some(&stop_lease),
        "synthetic-restart".into(),
        MajorOpKind::RestartAgent,
        "synthetic-member".into(),
        1_000,
    )
    .unwrap();
    let lease = initial_restart
        .take_over("replacement-member".into(), initial_restart.lease_until_ms)
        .unwrap();
    assert!(lease.op_fence > lease.originating_fence());
    agent.status = AgentStatus::Restarting;
    agent.hydrate_operation_lease(Some(lease.clone()));
    let runtime = RuntimeIdentity {
        sandbox_id: agent.sandbox_id.to_string(),
        generation: 1,
        home_identity: "a".repeat(43),
        boot_id: "b".repeat(32),
    };
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent")
        .to_string();
    let slot = AgentSlot::new(agent.id.as_str());
    let payload = RestartAgentPayload {
        rt_op_id: effect.clone(),
        agent: ReopenAgent {
            agent_id: slot.clone(),
            conversation_id: layer3_adapter::ConversationId::new(conversation),
            cwd: "/home/cma/project/.worktrees/wt-1".into(),
            home: "/home/cma/.cma/agents/fixture/home".into(),
            launch: AgentProcessPlan {
                program: "fixture".into(),
                args: Vec::new(),
                env: Default::default(),
            },
        },
    };
    let attachment = AgentOpenRequest::new(
        effect,
        RuntimeOptions {
            slot,
            ..RuntimeOptions::default()
        },
        Some(conversation.into()),
    );
    let dispatch = PinnedRestartDispatch {
        operation_id: lease.op_id.clone(),
        write_fence: lease.op_fence,
        payload_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        payload,
        provenance: MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: runtime.clone(),
            workspace_id: Some(agent.workspace_id.to_string()),
        },
        attachment: attachment.clone(),
        stream_id: None,
    };
    let acceptance = AgentRestartAcceptance {
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        operation_id: lease.op_id.clone(),
        next_incarnation: 2,
        accepted_at: agent.updated_at.clone(),
        revision: agent.revision - 1,
        predecessor_stop_operation: stop_lease.op_id.clone(),
        source: Some(AgentRestartSource {
            qualified_runtime: None,
            conversation_id: conversation.into(),
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: agent.workspace_id.clone(),
                runtime: AgentRuntimeLineage {
                    sandbox_id: agent.sandbox_id.clone(),
                    generation: runtime.generation,
                    home_identity: runtime.home_identity.clone(),
                    boot_id: runtime.boot_id.clone(),
                },
                operation_id: stop_lease.op_id.clone(),
                originating_fence: stop_lease.originating_fence(),
                completed_at: agent.updated_at.clone(),
            },
            worktree_revision: 1,
            workspace_revision: 1,
            sandbox_revision: 1,
        }),
    };
    let predecessor = RestartRelayPredecessor {
        effect_id: "c".repeat(64),
        request_sha256: "d".repeat(64),
        conversation_id: conversation.into(),
        boot_id: runtime.boot_id,
    };
    let stored_row = |dispatch: &PinnedRestartDispatch,
                      acceptance: &AgentRestartAcceptance,
                      predecessor: &RestartRelayPredecessor| {
        let mut row = crate::store::agents::agent_document(&agent).unwrap();
        row.insert(
            "op_lease",
            mongodb::bson::serialize_to_bson(&lease).unwrap(),
        );
        row.insert(
            PINNED_RESTART_DISPATCH,
            mongodb::bson::serialize_to_bson(dispatch).unwrap(),
        );
        row.insert(
            ACTIVE_RESTART_FIELD,
            mongodb::bson::serialize_to_bson(acceptance).unwrap(),
        );
        row.insert(
            ACTIVE_RESTART_RELAY_PREDECESSOR,
            mongodb::bson::serialize_to_bson(predecessor).unwrap(),
        );
        row
    };
    assert!(dispatch.matches(&agent, &lease));
    let mut other_operation = dispatch.clone();
    other_operation.operation_id = "other".into();
    assert!(!other_operation.matches(&agent, &lease));
    let mut other_sandbox = dispatch.clone();
    other_sandbox.provenance.runtime.sandbox_id = "other-sandbox".into();
    assert!(!other_sandbox.matches(&agent, &lease));
    let mut other_conversation = agent.clone();
    other_conversation.conversation.conversation_id = Some("other-conversation".into());
    assert!(!dispatch.matches(&other_conversation, &lease));
    assert_eq!(
        crate::store::agents::read_agent(&stored_row(&dispatch, &acceptance, &predecessor))
            .unwrap(),
        agent
    );
    assert_eq!(
        read_relay_predecessor(
            &stored_row(&dispatch, &acceptance, &predecessor),
            &agent,
            &attachment
        )
        .unwrap(),
        Some(predecessor.clone())
    );

    let wrong_attachment = AgentOpenRequest::new(
        attachment.operation_id.clone(),
        RuntimeOptions {
            slot: AgentSlot::new("synthetic-sibling"),
            ..attachment.options.clone()
        },
        attachment.resume_conversation.clone(),
    );
    assert!(wrong_attachment.has_valid_sha256());
    let wrong_dispatch = PinnedRestartDispatch {
        attachment: wrong_attachment.clone(),
        ..dispatch.clone()
    };
    assert!(!wrong_dispatch.matches(&agent, &lease));
    assert_eq!(
        read_relay_predecessor(
            &stored_row(&wrong_dispatch, &acceptance, &predecessor),
            &agent,
            &wrong_attachment
        )
        .unwrap(),
        None
    );

    let mut wrong_agent = acceptance.clone();
    wrong_agent.source.as_mut().unwrap().stop.agent_id = layer2_core::AgentId("agt_sibling".into());
    let mut wrong_workspace = acceptance.clone();
    wrong_workspace.source.as_mut().unwrap().stop.workspace_id =
        layer2_core::WorkspaceId("wks_sibling".into());
    let mut wrong_stop_operation = acceptance.clone();
    wrong_stop_operation
        .source
        .as_mut()
        .unwrap()
        .stop
        .operation_id = "other-stop".into();
    let mut empty_stop_operation = acceptance.clone();
    empty_stop_operation.predecessor_stop_operation.clear();
    empty_stop_operation
        .source
        .as_mut()
        .unwrap()
        .stop
        .operation_id
        .clear();
    let mut future_revision = acceptance.clone();
    future_revision.revision = agent.revision + 1;
    let mut zero_revision = acceptance.clone();
    zero_revision.revision = 0;
    for wrong in [
        wrong_agent,
        wrong_workspace,
        wrong_stop_operation,
        empty_stop_operation,
        future_revision,
        zero_revision,
    ] {
        assert_eq!(
            read_relay_predecessor(
                &stored_row(&dispatch, &wrong, &predecessor),
                &agent,
                &attachment
            )
            .unwrap(),
            None
        );
    }
    for fence in [0, lease.originating_fence(), lease.op_fence] {
        let mut wrong = acceptance.clone();
        wrong.source.as_mut().unwrap().stop.originating_fence = fence;
        assert_eq!(
            read_relay_predecessor(
                &stored_row(&dispatch, &wrong, &predecessor),
                &agent,
                &attachment
            )
            .unwrap(),
            None,
            "unexpected qualification for Stop fence {fence}"
        );
    }

    let mut wrong_conversation = acceptance;
    let mut misleading_predecessor = predecessor;
    wrong_conversation.source.as_mut().unwrap().conversation_id = "another-conversation".into();
    misleading_predecessor.conversation_id = "another-conversation".into();
    assert_eq!(
        read_relay_predecessor(
            &stored_row(&dispatch, &wrong_conversation, &misleading_predecessor),
            &agent,
            &attachment
        )
        .unwrap(),
        None
    );
}

#[test]
fn relay_predecessor_prefers_the_last_completed_restart_and_requires_its_boot() {
    let agent = fixtures::agent();
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        agent_id: Some(agent.id.clone()),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "f".repeat(40),
        status: WorktreeStatus::Ready,
        revision: 4,
    };
    let runtime = AgentRuntimeLineage {
        sandbox_id: agent.sandbox_id.clone(),
        generation: 3,
        home_identity: "a".repeat(43),
        boot_id: "b".repeat(32),
    };
    let source = AgentRestartSource {
        qualified_runtime: None,
        conversation_id: "retained-conversation".into(),
        stop: AgentStopReceipt {
            agent_id: agent.id.clone(),
            workspace_id: agent.workspace_id.clone(),
            runtime: runtime.clone(),
            operation_id: "current-stop".into(),
            originating_fence: 22,
            completed_at: agent.updated_at.clone(),
        },
        worktree_revision: worktree.revision,
        workspace_revision: 1,
        sandbox_revision: 1,
    };
    let startup_provenance = MutationProvenance {
        originating_fence: 3,
        runtime: RuntimeIdentity {
            sandbox_id: runtime.sandbox_id.to_string(),
            generation: runtime.generation,
            home_identity: runtime.home_identity.clone(),
            boot_id: runtime.boot_id.clone(),
        },
        workspace_id: Some(agent.workspace_id.to_string()),
    };
    let startup_key = DeterministicKeyTree::new(agent.id.as_str(), "startup", 3)
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let startup_proof = AgentStartupReady {
        agent_id: agent.id.clone(),
        effect_key: startup_key.clone(),
        open_request_sha256: "4".repeat(64),
        authority_fence: 4,
        runtime_generation: 3,
        conversation_id: source.conversation_id.clone(),
        worktree_path: worktree.path.clone(),
        worktree_branch: worktree.branch.clone(),
        worktree_base_commit: worktree.base_commit.clone(),
    };
    let mut row = doc! {"startup_ready_receipt": {
        "operation_id": "startup",
        "originating_fence": 3_i64,
        "agent_created_at": &agent.created_at,
        "open_request_sha256": &startup_proof.open_request_sha256,
        "proof": mongodb::bson::serialize_to_bson(&startup_proof).unwrap(),
        "open_provenance": mongodb::bson::serialize_to_bson(&startup_provenance).unwrap(),
    }};
    let predecessor = || RestartRelayPredecessor {
        effect_id: startup_key.clone(),
        request_sha256: startup_proof.open_request_sha256.clone(),
        conversation_id: source.conversation_id.clone(),
        boot_id: runtime.boot_id.clone(),
    };
    assert_eq!(
        relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
        Some(predecessor())
    );

    let operation_id = "previous-restart";
    let effect = DeterministicKeyTree::new(agent.id.as_str(), operation_id, 18)
        .supervisor_operation_key("restart_agent")
        .to_string();
    let slot = AgentSlot::new(agent.id.as_str());
    let conversation_id = layer3_adapter::ConversationId::new(source.conversation_id.clone());
    let payload = RestartAgentPayload {
        rt_op_id: effect.clone(),
        agent: ReopenAgent {
            agent_id: slot.clone(),
            conversation_id: conversation_id.clone(),
            cwd: worktree.path.clone(),
            home: "/home/cma/.cma/agents/fixture/home".into(),
            launch: AgentProcessPlan {
                program: "fixture".into(),
                args: Vec::new(),
                env: Default::default(),
            },
        },
    };
    let dispatch = PinnedRestartDispatch {
        operation_id: operation_id.into(),
        write_fence: 19,
        payload_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        payload,
        provenance: MutationProvenance {
            originating_fence: 18,
            ..startup_provenance
        },
        attachment: AgentOpenRequest::new(
            effect.clone(),
            RuntimeOptions {
                slot: slot.clone(),
                ..RuntimeOptions::default()
            },
            Some(source.conversation_id.clone()),
        ),
        stream_id: None,
    };
    let response = RestartAgentResponse {
        authority_fence: 19,
        receipt: RestartAgentReceipt {
            rt_op_id: effect.clone(),
            reopened: Reopened {
                agent_id: slot,
                conversation_id,
            },
        },
        runtime_status: None,
    };
    let finality = DurableAgentControlReceipt::restart(&dispatch.request(), response).unwrap();
    row.insert(
        SETTLED_RESTART_DISPATCH,
        mongodb::bson::serialize_to_bson(&dispatch).unwrap(),
    );
    row.insert(
        "agent_restart_finality",
        mongodb::bson::serialize_to_bson(&finality).unwrap(),
    );
    assert_eq!(
        relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
        Some(RestartRelayPredecessor {
            effect_id: effect,
            request_sha256: dispatch.attachment.request_sha256,
            ..predecessor()
        })
    );

    row.get_document_mut("agent_restart_finality")
        .unwrap()
        .get_document_mut("provenance")
        .unwrap()
        .get_document_mut("runtime")
        .unwrap()
        .insert("boot_id", "c".repeat(32));
    assert_eq!(
        relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
        None
    );
}
