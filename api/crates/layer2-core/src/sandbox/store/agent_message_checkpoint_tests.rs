use crate::sandbox::agent_io::AgentCommandPolicy;
use crate::sandbox::AgentUpdateOutcomeExt;
use super::*;
use crate::{
    ids::{
        AgentCommandId, AgentId, AgentProfileId, AgentResponseId, SandboxId, SubjectId,
        WorkspaceId, WorktreeId,
    },
    profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort},
    sandbox::{
        agent_io::{
            AdmissionReceipt, AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision,
            AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentOwner,
            AgentResponseStatus, AgentSourceKind, CommandClaim, CommandDispatch, CommandWorkState,
            AGENT_IO_SCHEMA_VERSION,
        },
        turn_timeout::{
            TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause, TurnTimeoutError,
            TurnTimeoutSettlement,
        },
        AgentOperationDelivery, AgentOrigin, AgentStatus, AgentWorkState, ConversationState,
    },
    RuntimeCapabilities, RuntimeCapability,
};

const NOW: &str = "2026-11-28T00:00:00Z";
const DEADLINE: &str = "2026-11-28T00:10:00Z";
const CONVERSATION: &str = "conv-checkpoint-fixture";

fn agent(status: AgentStatus, active_turn: Option<u64>, generation: u64, last_seq: u64) -> Agent {
    Agent {
        id: AgentId("agt_checkpoint_unit".into()),
        worktree_id: WorktreeId("wkt_checkpoint_unit".into()),
        workspace_id: WorkspaceId("wks_checkpoint_unit".into()),
        sandbox_id: SandboxId("sbx_checkpoint_unit".into()),
        owner: SubjectId::new("owner-unit"),
        creation_key: "manual:checkpoint-unit".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_checkpoint_unit".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Interrupt,
        ]),
        status,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some(CONVERSATION.into()),
            runtime_generation: Some(generation),
            last_seq,
            first_message: None,
            active_turn,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: Some(NOW.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 4,
    }
}

fn output_source(cursor: u64) -> layer3_adapter::RuntimeOutputSource {
    layer3_adapter::RuntimeOutputSource {
        stream_id: "11111111-1111-4111-8111-111111111111".into(),
        cursor,
        native_conversation_id: CONVERSATION.into(),
        payload_sha256: "c".repeat(64),
    }
}

fn checkpoint(
    agent: &Agent,
    content: &str,
    text_published: bool,
    output: Option<layer3_adapter::RuntimeOutputSource>,
) -> AgentMessageCheckpoint {
    AgentMessageCheckpoint {
        version: 1,
        update_id: "22222222-2222-4222-8222-222222222222".into(),
        update_fingerprint: "d".repeat(64),
        native_conversation_id: CONVERSATION.into(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
        active_turn: agent.conversation.active_turn,
        after_seq: agent.conversation.last_seq,
        assembly: AgentMessageAssembly {
            message_id: (!content.is_empty()).then(|| "msg-1".into()),
            content: content.into(),
            text_published,
            ..AgentMessageAssembly::default()
        },
        outcome: AgentUpdateOutcome::quiet(),
        output,
    }
}

#[test]
fn a_checkpoint_refuses_an_output_it_cannot_own_and_an_oversized_encoding() {
    let current = agent(AgentStatus::Working, Some(5), 1, 10);
    let valid = checkpoint(&current, "text", true, Some(output_source(4)));
    let refused = |changed: &AgentMessageCheckpoint| {
        assert!(matches!(
            changed.validate(),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid agent message checkpoint"
        ));
    };
    valid.validate().unwrap();
    checkpoint(&current, "text", true, None).validate().unwrap();

    let edits: [fn(&mut layer3_adapter::RuntimeOutputSource); 5] = [
        |output| output.native_conversation_id = "conv-other".into(),
        |output| output.stream_id = "not-a-uuid".into(),
        |output| output.cursor = 0,
        |output| output.payload_sha256 = "c".repeat(63),
        |output| output.payload_sha256 = "g".repeat(64),
    ];
    for edit in edits {
        let mut changed = valid.clone();
        edit(changed.output.as_mut().unwrap());
        refused(&changed);
    }

    // Digests were always read in either case.
    let mut upper = valid.clone();
    upper.update_fingerprint = "D".repeat(64);
    upper.output.as_mut().unwrap().payload_sha256 = "C".repeat(64);
    upper.validate().unwrap();
    upper.update_fingerprint = "g".repeat(64);
    refused(&upper);

    const LIMIT: usize = 8 * 1024 * 1024;
    let mut large = valid;
    large.outcome.appended = vec![crate::sandbox::AgentLogEntry {
        agent_id: current.id.clone(),
        seq: 10,
        appended_at: String::new(),
        kind: crate::sandbox::AgentLogKind::ConversationOpened {
            conversation_id: CONVERSATION.into(),
            runtime_generation: 1,
        },
    }];
    let rest = LIMIT - serde_json::to_vec(&large).unwrap().len();
    large.outcome.appended[0].appended_at = "0".repeat(rest);
    assert_eq!(serde_json::to_vec(&large).unwrap().len(), LIMIT);
    large.validate().unwrap();
    large.outcome.appended[0].appended_at.push('0');
    refused(&large);
}

#[test]
fn mid_turn_runtime_generation_reconnect_preserves_published_text_assembly() {
    let current = agent(AgentStatus::Working, Some(5), 1, 10);
    let mut next = current.clone();
    next.revision += 1;
    next.conversation.runtime_generation = Some(2);
    next.conversation.last_seq = 11;

    let published = checkpoint(&current, "streamed prefix", true, Some(output_source(4)));
    let carried = published.advance(&current, &next).unwrap();
    carried.validate().unwrap();
    assert_eq!(carried.runtime_generation, 2);
    assert_eq!(carried.active_turn, Some(5));
    assert_eq!(carried.after_seq, 11);
    assert_eq!(carried.assembly, published.assembly);
    assert_eq!(carried.assembly.published_text(), Some("streamed prefix"));
    assert_eq!(carried.output, None);
    assert!(carried.matches(&next));

    // Unpublished drafts still reset on generation change.
    let unpublished = checkpoint(&current, "draft only", false, Some(output_source(4)));
    let reset = unpublished.advance(&current, &next).unwrap();
    assert!(reset.assembly.is_empty());
    assert_eq!(reset.output, None);

    // An already-mismatched anchor preserves published text without masking the gap.
    let mut stranded = published.clone();
    stranded.after_seq = 8;
    let carried_stranded = stranded.advance(&current, &next).unwrap();
    assert_eq!(carried_stranded.runtime_generation, 2);
    assert_eq!(carried_stranded.assembly, published.assembly);
    assert_eq!(carried_stranded.after_seq, 8);
    assert!(!carried_stranded.matches(&next));
}

#[test]
fn non_recorder_append_and_new_turn_start_keep_checkpoint_anchored() {
    let working = agent(AgentStatus::Working, Some(5), 1, 10);
    let active_cp = checkpoint(&working, "published prefix", true, Some(output_source(2)));

    // Mid-turn non-recorder append (e.g., PublishConnection / OperationDeliveryChanged).
    let mut after_append = working.clone();
    after_append.revision += 1;
    after_append.conversation.last_seq = 11;
    let carried = active_cp.advance(&working, &after_append).unwrap();
    assert_eq!(carried.after_seq, 11);
    assert_eq!(carried.assembly, active_cp.assembly);
    assert!(carried.matches(&after_append));

    // Closing the turn still clears assembly and invalidates matches().
    let mut closed = after_append.clone();
    closed.revision += 1;
    closed.status = AgentStatus::Ready;
    closed.conversation.active_turn = None;
    closed.conversation.last_seq = 12;
    let invalidated = carried.advance(&after_append, &closed).unwrap();
    assert!(invalidated.assembly.is_empty());
    assert!(!invalidated.matches(&closed));
    assert_eq!(invalidated.update_id, active_cp.update_id);

    // Starting Turn 2 from an idle anchored checkpoint carries active_turn & after_seq.
    let idle = agent(AgentStatus::Ready, None, 1, 12);
    let idle_cp = checkpoint(&idle, "", false, Some(output_source(5)));
    let mut turn_two = idle.clone();
    turn_two.revision += 1;
    turn_two.status = AgentStatus::Working;
    turn_two.conversation.active_turn = Some(14);
    turn_two.conversation.last_seq = 15;
    let carried_turn_two = idle_cp.advance(&idle, &turn_two).unwrap();
    carried_turn_two.validate().unwrap();
    assert_eq!(carried_turn_two.active_turn, Some(14));
    assert_eq!(carried_turn_two.after_seq, 15);
    assert_eq!(carried_turn_two.output, idle_cp.output);
    assert_eq!(carried_turn_two.update_id, idle_cp.update_id);
    assert!(carried_turn_two.matches(&turn_two));

    // A genuinely mismatched anchor is never blindly advanced on same-turn writes.
    let mut mismatched = active_cp.clone();
    mismatched.after_seq = 7;
    assert_eq!(
        mismatched.advance(&working, &after_append).unwrap(),
        mismatched
    );
}

#[test]
fn turn_timeout_prepare_allows_empty_stale_checkpoint_but_rejects_mismatched_open_assembly() {
    let mut current = agent(AgentStatus::Working, Some(14), 2, 15);
    let now_ms = crate::seconds_from_rfc3339(NOW).unwrap() as i64 * 1_000;
    let command_id = AgentCommandId("cmd_timeout_unit".into());
    let binding = TurnTimeoutBinding {
        agent_id: current.id.clone(),
        creation_key: current.creation_key.clone(),
        creation_fingerprint: current.creation_fingerprint.clone(),
        command_id: command_id.clone(),
        turn_sequence: 14,
        operation_sequence: 13,
        runtime_generation: 2,
        runtime_boot: "e".repeat(32),
        conversation_id: CONVERSATION.into(),
        prompt_id: layer3_adapter::PromptIdentity::new(CONVERSATION, 2, 14)
            .as_str()
            .into(),
    };
    current.conversation.turn_timeout = Some(
        TurnTimeout::admit_timeout(
            binding,
            "33333333-3333-4333-8333-333333333333".into(),
            TurnTimeoutCause::ServiceDeadline,
            now_ms - 1_000,
            now_ms,
        )
        .unwrap(),
    );
    let msg = AgentCommand::message("hello");
    let command = AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: command_id.clone(),
                agent_id: current.id.clone(),
                owner: AgentOwner::Person {
                    subject: current.owner.clone(),
                },
                actor: AgentActor::Human {
                    subject: current.owner.clone(),
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::Api,
                    reference: "test".into(),
                },
                correlation_id: "corr-timeout".into(),
                request_fingerprint: msg.fingerprint().unwrap(),
                authorization: AgentAuthorizationRevision {
                    authority_id: "auth:owner".into(),
                    policy_revision: 1,
                    grant_revision: None,
                    replay_principal: None,
                },
                command: msg,
            },
            response_id: Some(AgentResponseId("rsp_timeout".into())),
            admitted_at: NOW.into(),
            agent_order: 1,
            event_cursor: 12,
        },
        key_sha256: "f".repeat(64),
        queue_deadline: DEADLINE.into(),
        status: AgentResponseStatus::InProgress,
        revision: 2,
        target_turn: None,
        work: CommandWorkState {
            dispatch: Some(CommandDispatch {
                claim: CommandClaim {
                    agent_id: current.id.clone(),
                    command_id,
                    holder: "worker".into(),
                    fence: 1,
                },
                operation_sequence: 13,
                turn_sequence: 14,
                runtime_generation: 2,
                fenced_at: NOW.into(),
                delivery: AgentOperationDelivery::WriteConfirmed,
            }),
            ..CommandWorkState::default()
        },
    };

    // Empty checkpoint from earlier turn & generation succeeds and drops old-gen output.
    let prior_gen = agent(AgentStatus::Ready, None, 1, 10);
    let stale_empty = checkpoint(&prior_gen, "", false, Some(output_source(3)));
    let settlement = TurnTimeoutSettlement::prepare(
        AgentMessageSnapshot {
            agent: current.clone(),
            checkpoint: Some(stale_empty),
        },
        command.clone(),
        1,
        NOW.into(),
    )
    .unwrap();
    assert_eq!(settlement.checkpoint().output, None);

    // Same-generation empty stale anchor succeeds and preserves durable output cursor.
    let prior_turn = agent(AgentStatus::Ready, None, 2, 12);
    let same_gen_empty = checkpoint(&prior_turn, "", false, Some(output_source(9)));
    let settlement = TurnTimeoutSettlement::prepare(
        AgentMessageSnapshot {
            agent: current.clone(),
            checkpoint: Some(same_gen_empty),
        },
        command.clone(),
        1,
        NOW.into(),
    )
    .unwrap();
    assert_eq!(settlement.checkpoint().output, Some(output_source(9)));

    // Mismatched non-empty assembly still fails closed with Conflict.
    let mut mismatched_open = checkpoint(&current, "unfinished text", true, None);
    mismatched_open.after_seq = 14;
    assert_eq!(
        TurnTimeoutSettlement::prepare(
            AgentMessageSnapshot {
                agent: current.clone(),
                checkpoint: Some(mismatched_open),
            },
            command.clone(),
            1,
            NOW.into(),
        )
        .err(),
        Some(TurnTimeoutError::Conflict)
    );

    // Future-generation checkpoint still fails closed with Conflict.
    let future_agent = agent(AgentStatus::Ready, None, 3, 15);
    let future_empty = checkpoint(&future_agent, "", false, None);
    assert_eq!(
        TurnTimeoutSettlement::prepare(
            AgentMessageSnapshot {
                agent: current,
                checkpoint: Some(future_empty),
            },
            command,
            1,
            NOW.into(),
        )
        .err(),
        Some(TurnTimeoutError::Conflict)
    );
}
