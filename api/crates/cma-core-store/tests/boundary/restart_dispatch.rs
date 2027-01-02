//! The pinned Restart of an Agent and the relay effect that a new Restart follows, with real requests and rows.
use cma_core_store::agent_restart_dispatch::{
    decode_field, relay_predecessor as qualify, PinnedRestartDispatch, RestartRelayPredecessor,
    ACTIVE_RESTART_RELAY_PREDECESSOR, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use layer2_core::{
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{
            AgentRestartAcceptance, AgentRestartSource, AgentRuntimeLineage, AgentStartupReady,
            AgentStopReceipt, SandboxStoreError,
        },
        Agent, AgentStatus, Worktree, WorktreeStatus,
    },
    DeterministicKeyTree,
};
use layer3_adapter::{
    wire::v4::{
        AgentProcessPlan, MutationProvenance, ReopenAgent, Reopened, RestartAgentPayload,
        RestartAgentReceipt, RestartAgentRequest, RestartAgentResponse, RuntimeIdentity,
    },
    AgentOpenRequest, AgentSlot, RuntimeOptions,
};
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, Document};

const ACTIVE_RESTART_FIELD: &str = "control_restart_active_v1";

/// The Agent of a row, with the operation that stands beside its record.
fn stored_agent(row: &Document) -> Agent {
    let mut agent: Agent = deserialize_from_bson(row.get("record").unwrap().clone()).unwrap();
    agent.hydrate_operation_lease(decode_field(row, "op_lease").unwrap());
    agent
}

/// The stored receipt of a settled Restart, as the service writes it.
fn finality(dispatch: &PinnedRestartDispatch, response: &RestartAgentResponse) -> Bson {
    let mut stored = doc! {"operation": "restart"};
    stored.insert(
        "provenance",
        serialize_to_bson(&dispatch.provenance).unwrap(),
    );
    stored.insert("response", serialize_to_bson(response).unwrap());
    Bson::Document(stored)
}

fn read_finality(
    row: &Document,
) -> Result<Option<(MutationProvenance, RestartAgentResponse)>, SandboxStoreError> {
    let Some(stored) = decode_field::<Document>(row, "agent_restart_finality")? else {
        return Ok(None);
    };
    let provenance = decode_field(&stored, "provenance")?;
    Ok(provenance.zip(decode_field(&stored, "response")?))
}

/// The service accepts a reply for the same operation, slot and conversation.
fn proves(request: &RestartAgentRequest, response: RestartAgentResponse) -> bool {
    response.authority_fence == request.authority_fence
        && response.receipt.rt_op_id == request.request.rt_op_id
        && response.receipt.reopened.agent_id == request.request.agent.agent_id
        && response.receipt.reopened.conversation_id == request.request.agent.conversation_id
}

fn relay_predecessor(
    row: &Document,
    agent: &Agent,
    worktree: &Worktree,
    source: &AgentRestartSource,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    qualify(row, agent, worktree, source, read_finality, proves)
}

fn read_relay_predecessor(
    row: &Document,
    agent: &Agent,
    successor: &AgentOpenRequest,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    let lease: ActiveOpLease = decode_field(row, "op_lease")?.ok_or(SandboxStoreError::Conflict)?;
    let Some(dispatch): Option<PinnedRestartDispatch> = decode_field(row, PINNED_RESTART_DISPATCH)?
    else {
        return Ok(None);
    };
    let accepted: AgentRestartAcceptance =
        decode_field(row, ACTIVE_RESTART_FIELD)?.ok_or(SandboxStoreError::Conflict)?;
    let source = accepted
        .source
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let runtime = &dispatch.provenance.runtime;
    if lease.op_kind != MajorOpKind::RestartAgent
        || lease.phase != OpExecPhase::Executing
        || accepted.operation_id != lease.op_id
        || accepted.agent_id != agent.id
        || accepted.worktree_id != agent.worktree_id
        || accepted.revision == 0
        || accepted.revision > agent.revision
        || Some(accepted.next_incarnation)
            != agent
                .conversation
                .runtime_generation
                .and_then(|generation| generation.checked_add(1))
        || source.stop.agent_id != agent.id
        || source.stop.workspace_id != agent.workspace_id
        || source.stop.operation_id.is_empty()
        || source.stop.operation_id != accepted.predecessor_stop_operation
        || source.stop.originating_fence == 0
        || source.stop.originating_fence >= lease.originating_fence()
        || successor.resume_conversation.as_deref() != Some(source.conversation_id.as_str())
        || stored_agent(row) != *agent
        || dispatch.write_fence != lease.op_fence
        || !dispatch.matches(agent, &lease)
        || dispatch.attachment != *successor
        || runtime.sandbox_id != source.runtime().sandbox_id.as_str()
        || runtime.generation != source.runtime().generation
        || runtime.home_identity != source.runtime().home_identity
        || runtime.boot_id != source.runtime().boot_id
    {
        return Ok(None);
    }
    Ok(
        decode_field::<RestartRelayPredecessor>(row, ACTIVE_RESTART_RELAY_PREDECESSOR)?.filter(
            |predecessor| {
                predecessor.effect_id != successor.operation_id
                    && predecessor.conversation_id == source.conversation_id
                    && predecessor.boot_id == source.stop.runtime.boot_id
            },
        ),
    )
}

struct Running {
    agent: Agent,
    lease: ActiveOpLease,
    stop_lease: ActiveOpLease,
    runtime: RuntimeIdentity,
    dispatch: PinnedRestartDispatch,
}

/// A Restart that another member took over after its dispatch was pinned.
fn running() -> Running {
    let mut agent = super::retained_decisions::agent();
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
        attachment,
        stream_id: None,
    };
    Running {
        agent,
        lease,
        stop_lease,
        runtime,
        dispatch,
    }
}

#[test]
fn relay_successor_refuses_a_different_slot_or_stop_identity() {
    let Running {
        agent,
        lease,
        stop_lease,
        runtime,
        dispatch,
    } = running();
    let attachment = dispatch.attachment.clone();
    let conversation = "retained-conversation";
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
        let mut row = doc! {"record": serialize_to_bson(&agent).unwrap()};
        row.insert("op_lease", serialize_to_bson(&lease).unwrap());
        row.insert(
            PINNED_RESTART_DISPATCH,
            serialize_to_bson(dispatch).unwrap(),
        );
        row.insert(ACTIVE_RESTART_FIELD, serialize_to_bson(acceptance).unwrap());
        row.insert(
            ACTIVE_RESTART_RELAY_PREDECESSOR,
            serialize_to_bson(predecessor).unwrap(),
        );
        row
    };
    assert!(dispatch.matches(&agent, &lease));
    assert_eq!(
        stored_agent(&stored_row(&dispatch, &acceptance, &predecessor)),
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

struct Stopped {
    agent: Agent,
    worktree: Worktree,
    source: AgentRestartSource,
    startup_key: String,
    startup_proof: AgentStartupReady,
    startup_provenance: MutationProvenance,
    row: Document,
}

/// A stopped Agent whose row still holds the witness of its first open.
fn stopped() -> Stopped {
    let agent = super::retained_decisions::agent();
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
    let row = doc! {"startup_ready_receipt": {
        "operation_id": "startup",
        "originating_fence": 3_i64,
        "agent_created_at": &agent.created_at,
        "open_request_sha256": &startup_proof.open_request_sha256,
        "proof": serialize_to_bson(&startup_proof).unwrap(),
        "open_provenance": serialize_to_bson(&startup_provenance).unwrap(),
    }};
    Stopped {
        agent,
        worktree,
        source,
        startup_key,
        startup_proof,
        startup_provenance,
        row,
    }
}

/// The Restart that opened the relay after the first open, with its reply.
fn previous(stopped: &Stopped) -> (PinnedRestartDispatch, RestartAgentResponse) {
    let Stopped {
        agent,
        worktree,
        source,
        startup_provenance,
        ..
    } = stopped;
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
            ..startup_provenance.clone()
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
    (dispatch, response)
}

/// The row after that Restart settled.
fn settled(stopped: &Stopped) -> (Document, PinnedRestartDispatch, RestartAgentResponse) {
    let (dispatch, response) = previous(stopped);
    let mut row = stopped.row.clone();
    row.insert(
        SETTLED_RESTART_DISPATCH,
        serialize_to_bson(&dispatch).unwrap(),
    );
    row.insert("agent_restart_finality", finality(&dispatch, &response));
    (row, dispatch, response)
}

#[test]
fn relay_predecessor_prefers_the_last_completed_restart_and_requires_its_boot() {
    let fixture = stopped();
    let (dispatch, response) = previous(&fixture);
    let effect = dispatch.payload.rt_op_id.clone();
    let Stopped {
        agent,
        worktree,
        source,
        startup_key,
        startup_proof,
        mut row,
        ..
    } = fixture;
    let runtime = source.stop.runtime.clone();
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

    row.insert(
        SETTLED_RESTART_DISPATCH,
        serialize_to_bson(&dispatch).unwrap(),
    );
    row.insert("agent_restart_finality", finality(&dispatch, &response));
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

#[test]
fn a_pinned_restart_sends_its_original_request() {
    let dispatch = running().dispatch;
    let request = dispatch.request();
    assert_eq!(request.authority_fence, dispatch.write_fence);
    assert_eq!(request.request, dispatch.payload);
    assert_eq!(request.provenance, Some(dispatch.provenance));
}

#[test]
fn a_pinned_restart_stays_inside_its_operation() {
    let Running {
        agent,
        lease,
        dispatch,
        ..
    } = running();
    assert!(dispatch.matches(&agent, &lease));
    let origin = lease.originating_fence();
    for (fence, accepted) in [
        (origin - 1, false),
        (origin, true),
        (lease.op_fence, true),
        (lease.op_fence + 1, false),
    ] {
        let mut moved = dispatch.clone();
        moved.write_fence = fence;
        assert_eq!(moved.matches(&agent, &lease), accepted, "{fence}");
    }
    let changes: [fn(&mut PinnedRestartDispatch); 8] = [
        |dispatch| dispatch.operation_id.push('x'),
        |dispatch| dispatch.provenance.originating_fence += 1,
        |dispatch| dispatch.provenance.runtime.sandbox_id.push('x'),
        |dispatch| dispatch.provenance.workspace_id = None,
        |dispatch| dispatch.payload_sha256 = "0".repeat(64),
        |dispatch| dispatch.attachment.request_sha256 = "0".repeat(64),
        |dispatch| dispatch.payload.rt_op_id.push('x'),
        |dispatch| dispatch.stream_id = Some(uuid::Uuid::nil()),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = dispatch.clone();
        change(&mut other);
        assert!(!other.matches(&agent, &lease), "{index}");
    }
    let mut streamed = dispatch.clone();
    streamed.stream_id = Some(uuid::Uuid::from_u128(1));
    assert!(streamed.matches(&agent, &lease));
    let mut unnamed = agent;
    unnamed.conversation.conversation_id = None;
    assert!(!dispatch.matches(&unnamed, &lease));
}

#[test]
fn a_settled_restart_ran_on_the_stopped_runtime() {
    let fixture = stopped();
    let (row, dispatch, response) = settled(&fixture);
    let relay = |row: &Document, source: &AgentRestartSource| {
        relay_predecessor(row, &fixture.agent, &fixture.worktree, source).unwrap()
    };
    assert!(relay(&row, &fixture.source).is_some());
    let changes: [fn(&mut AgentRestartSource); 6] = [
        |source| source.stop.runtime.generation += 1,
        |source| source.stop.runtime.home_identity.push('x'),
        |source| source.stop.runtime.boot_id.push('x'),
        |source| source.stop.runtime.sandbox_id.0.push('x'),
        |source| source.stop.originating_fence = 19,
        |source| source.conversation_id.push('x'),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut source = fixture.source.clone();
        change(&mut source);
        assert_eq!(relay(&row, &source), None, "{index}");
    }
    let mut foreign = response;
    foreign.authority_fence += 1;
    let mut unproved = row.clone();
    unproved.insert("agent_restart_finality", finality(&dispatch, &foreign));
    assert_eq!(relay(&unproved, &fixture.source), None);
    let mut unsettled = row;
    unsettled.remove("agent_restart_finality");
    assert_eq!(relay(&unsettled, &fixture.source), None);
}

#[test]
fn a_first_open_agrees_with_its_witness() {
    let fixture = stopped();
    let relay = |row: &Document| {
        relay_predecessor(row, &fixture.agent, &fixture.worktree, &fixture.source).unwrap()
    };
    assert!(relay(&fixture.row).is_some());
    for (field, changed) in [
        ("operation_id", Bson::String(String::new())),
        ("operation_id", Bson::String("other".into())),
        ("originating_fence", Bson::Int64(4)),
        ("originating_fence", Bson::Int32(3)),
        ("agent_created_at", Bson::Null),
        ("open_request_sha256", Bson::String("5".repeat(64))),
        ("proof", Bson::Null),
        ("open_provenance", Bson::Null),
    ] {
        let mut row = fixture.row.clone();
        let witness = row.get_document_mut("startup_ready_receipt").unwrap();
        witness.insert(field, changed);
        assert_eq!(relay(&row), None, "{field}");
    }
    let changes: [fn(&mut AgentStartupReady); 8] = [
        |proof| proof.authority_fence = 2,
        |proof| proof.authority_fence = 22,
        |proof| proof.agent_id.0.push('x'),
        |proof| proof.effect_key.push('x'),
        |proof| proof.conversation_id.push('x'),
        |proof| proof.worktree_path.push('x'),
        |proof| proof.worktree_branch.push('x'),
        |proof| proof.worktree_base_commit.push('x'),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut proof = fixture.startup_proof.clone();
        change(&mut proof);
        let mut row = fixture.row.clone();
        let witness = row.get_document_mut("startup_ready_receipt").unwrap();
        witness.insert("proof", serialize_to_bson(&proof).unwrap());
        assert_eq!(relay(&row), None, "{index}");
    }
    for request in ["4".repeat(63), "A".repeat(64), "g".repeat(64)] {
        let mut proof = fixture.startup_proof.clone();
        proof.open_request_sha256 = request.clone();
        let mut row = fixture.row.clone();
        let witness = row.get_document_mut("startup_ready_receipt").unwrap();
        witness.insert("proof", serialize_to_bson(&proof).unwrap());
        witness.insert("open_request_sha256", request);
        assert_eq!(relay(&row), None);
    }
}

#[test]
fn only_a_stored_null_is_absent() {
    for (name, value) in super::bson_values::every_value() {
        let row = doc! {"field": value};
        let absent = matches!(decode_field::<Bson>(&row, "field"), Ok(None));
        assert_eq!(absent, name == "Null", "{name}");
    }
    let missing = decode_field::<Bson>(&Document::new(), "field");
    assert!(matches!(missing, Ok(None)));
}

#[test]
fn an_unreadable_field_names_itself() {
    let row = doc! {"number": 7_i64, "nothing": Bson::Null};
    assert_eq!(decode_field::<i64>(&row, "number").unwrap(), Some(7));
    assert_eq!(decode_field::<i64>(&row, "nothing").unwrap(), None);
    assert_eq!(decode_field::<i64>(&row, "missing").unwrap(), None);
    match decode_field::<String>(&row, "number") {
        Err(SandboxStoreError::Corrupt(text)) => {
            assert!(text.starts_with("invalid number: "), "{text}");
        }
        other => panic!("{other:?}"),
    }
}
