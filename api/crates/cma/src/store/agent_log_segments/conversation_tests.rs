use super::*;
use crate::store::agent_log_segments::{
    active_proof::ActiveProof,
    digest,
    writer_plan::{self, EncodedBatch, RolloverPermission, SourceFormat},
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::{AgentId, AgentProfileId, SandboxId, SubjectId, WorkspaceId, WorktreeId},
    profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort},
    sandbox::{
        AgentLogEntry, AgentLogKind, AgentMessageAssembly, AgentOrigin, AgentStatus,
        AgentUpdateOutcome, AgentWorkState, ConversationState, TypedFailure,
    },
    RuntimeCapabilities, RuntimeCapability,
};
use mongodb::bson::Document;

const NOW: &str = "2026-11-28T00:00:00Z";
const CONVERSATION: &str = "conv-segmented-unit";

fn working_agent(generation: u64, last_seq: u64) -> Agent {
    Agent {
        id: AgentId("agt_seg_unit".into()),
        worktree_id: WorktreeId("wkt_seg_unit".into()),
        workspace_id: WorkspaceId("wks_seg_unit".into()),
        sandbox_id: SandboxId("sbx_seg_unit".into()),
        owner: SubjectId::new("owner-seg"),
        creation_key: "manual:seg-unit".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_seg_unit".into()),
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
        status: AgentStatus::Working,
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
            active_turn: Some(5),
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

#[test]
fn one_publication_records_choice_before_output_revisions() {
    use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationKind, AgentSettings};
    use mongodb::bson::doc;

    let mut current = working_agent(4, 5);
    current.conversation.settings = Some(AgentSettings {
        model: "previous-model".into(),
        reasoning_effort: ThinkingEffort::High,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    });
    let mut next = current.clone();
    next.revision += 1;
    next.conversation.last_seq += 1;
    next.conversation.settings.as_mut().unwrap().model = "new-model".into();
    let row = doc! {
        "agent_command_admission_fence": 13_i64,
        "runtime_attachment": {
            "runtime_id": "fixture-runtime", "conversation_id": CONVERSATION,
            "provision_generation": 3_i64, "boot_id": "fixture-boot",
            "rt_op_id": "fixture-operation", "authority_fence": 2_i64,
            "conversation_generation": 4_i64,
        },
    };
    let entries = [AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 1,
        operation: AgentOperationKind::UpdateSettings,
        state: AgentOperationDelivery::ExecutionObserved,
    }];
    let mut fields = doc! {"unchanged": true};
    record_passed_output(&row, &current, &next, &entries, &mut fields);

    let choice = crate::store::retained_choice_warning::FIELD;
    let presentation = "agent_control_presentation_v1";
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["unchanged", choice, presentation]
    );
    assert!(fields.get_bool("unchanged").unwrap());
    let receipt = fields.get_document(choice).unwrap();
    assert_eq!(receipt.get_str("model").unwrap(), "new-model");
    assert_eq!(
        receipt.get_i64("agent_revision").unwrap(),
        next.revision as i64
    );
    let output = fields.get_document(presentation).unwrap();
    assert_eq!(output.get_i64("admission_fence").unwrap(), 13);
    assert_eq!(output.get_i64("through").unwrap(), next.revision as i64);
    assert_eq!(output.get_i64("turn").unwrap(), 5);
}

fn published_checkpoint(agent: &Agent, text: &str) -> AgentMessageCheckpoint {
    let mut assembly = serde_json::to_value(AgentMessageAssembly::default()).unwrap();
    assembly["message_id"] = serde_json::json!("reply-1");
    assembly["content"] = serde_json::json!(text);
    assembly["text_published"] = serde_json::json!(true);
    AgentMessageCheckpoint {
        version: 1,
        update_id: "55555555-5555-4555-8555-555555555555".into(),
        update_fingerprint: "c".repeat(64),
        native_conversation_id: CONVERSATION.into(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
        active_turn: agent.conversation.active_turn,
        after_seq: agent.conversation.last_seq,
        assembly: serde_json::from_value(assembly).unwrap(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    }
}

fn row_with_checkpoint(checkpoint: &AgentMessageCheckpoint) -> Document {
    let mut row = Document::new();
    domain::checkpoint::set_field(&mut row, checkpoint).unwrap();
    row
}

fn close_mutation(current: &Agent, logs: Vec<AgentLogKind>) -> AgentConversationMutation {
    let mut next = current.clone();
    next.revision += 1;
    next.status = AgentStatus::Ready;
    next.conversation.active_turn = None;
    next.conversation.last_seq += logs.len() as u64;
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: current.revision,
        expected_last_seq: current.conversation.last_seq,
        runtime_generation: current.conversation.runtime_generation.unwrap(),
        agent: next,
        appended_at: NOW.into(),
        agent_logs: logs,
    }
}

#[test]
fn finish_published_text_is_idempotent_and_preserves_guards() {
    let current = working_agent(1, 10);
    let cp = published_checkpoint(&current, "published answer");
    let row = row_with_checkpoint(&cp);

    // Splices once before TurnInterrupted.
    let mutation = close_mutation(
        &current,
        vec![
            AgentLogKind::TurnInterrupted { turn_sequence: 5 },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ],
    );
    let mut next = mutation.agent.clone();
    let mut logs = domain::conversation_logs(&mutation).unwrap();
    domain::checkpoint::finish_published_text(&row, &current, &mut next, &mut logs).unwrap();
    assert_eq!(next.conversation.last_seq, 13);
    assert_eq!(logs.len(), 3);
    assert_eq!(
        logs[0].kind,
        AgentLogKind::AgentMessage {
            content: "published answer".into(),
        }
    );
    assert_eq!(logs[0].seq, 11);
    assert_eq!(logs[1].seq, 12);
    assert_eq!(logs[2].seq, 13);

    // Calling again on a batch that already contains AgentMessage before terminal is a no-op.
    let snapshot_next = next.clone();
    let snapshot_logs = logs.clone();
    domain::checkpoint::finish_published_text(&row, &current, &mut next, &mut logs).unwrap();
    assert_eq!(next, snapshot_next);
    assert_eq!(logs, snapshot_logs);

    // A non-first matching AgentMessage before the terminal turn is also preserved without duplication.
    let non_first = close_mutation(
        &current,
        vec![
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Working,
            },
            AgentLogKind::AgentMessage {
                content: "published answer".into(),
            },
            AgentLogKind::TurnInterrupted { turn_sequence: 5 },
        ],
    );
    let mut next = non_first.agent.clone();
    let mut logs = domain::conversation_logs(&non_first).unwrap();
    let snapshot_next = next.clone();
    let snapshot_logs = logs.clone();
    domain::checkpoint::finish_published_text(&row, &current, &mut next, &mut logs).unwrap();
    assert_eq!(next, snapshot_next);
    assert_eq!(logs, snapshot_logs);

    // A terminal batch whose flushed AgentMessage differs from published text returns Corrupt.
    let mismatched_text = close_mutation(
        &current,
        vec![
            AgentLogKind::AgentMessage {
                content: "different answer".into(),
            },
            AgentLogKind::TurnInterrupted { turn_sequence: 5 },
        ],
    );
    let mut next = mismatched_text.agent.clone();
    let mut logs = domain::conversation_logs(&mismatched_text).unwrap();
    assert!(matches!(
        domain::checkpoint::finish_published_text(&row, &current, &mut next, &mut logs),
        Err(SandboxStoreError::Corrupt(_))
    ));

    // Mismatched checkpoint anchor still returns Conflict.
    let mut drifted = cp.clone();
    drifted.after_seq = 9;
    let drifted_row = row_with_checkpoint(&drifted);
    let mut next = mutation.agent.clone();
    let mut logs = domain::conversation_logs(&mutation).unwrap();
    assert_eq!(
        domain::checkpoint::finish_published_text(&drifted_row, &current, &mut next, &mut logs),
        Err(SandboxStoreError::Conflict)
    );

    // Closing without a terminal turn event still returns Corrupt.
    let no_terminal = close_mutation(
        &current,
        vec![AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Ready,
        }],
    );
    let mut next = no_terminal.agent.clone();
    let mut logs = domain::conversation_logs(&no_terminal).unwrap();
    assert!(matches!(
        domain::checkpoint::finish_published_text(&row, &current, &mut next, &mut logs),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn prepare_mutation_computes_post_splice_identity_and_result_digest() {
    let current = working_agent(1, 10);
    let cp = published_checkpoint(&current, "streamed reply");
    let row = row_with_checkpoint(&cp);
    let mutation = close_mutation(
        &current,
        vec![
            AgentLogKind::TurnInterrupted { turn_sequence: 5 },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ],
    );

    let prepared = prepare_mutation(&row, &current, &mutation, None).unwrap();
    assert!(prepared.spliced());
    let effective = prepared.effective();
    assert_eq!(effective.agent.conversation.last_seq, 13);
    assert_eq!(effective.agent_logs.len(), 3);
    assert_eq!(
        prepared.logs.iter().map(|e| &e.kind).collect::<Vec<_>>(),
        effective.agent_logs.iter().collect::<Vec<_>>()
    );

    let manual_post_splice = close_mutation(
        &current,
        vec![
            AgentLogKind::AgentMessage {
                content: "streamed reply".into(),
            },
            AgentLogKind::TurnInterrupted { turn_sequence: 5 },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ],
    );
    let pre_id = identity(&mutation, false, None).unwrap();
    let post_id = identity(effective, false, None).unwrap();
    let expected_id = identity(&manual_post_splice, false, None).unwrap();
    assert_ne!(pre_id.fingerprint, post_id.fingerprint);
    assert_eq!(post_id.fingerprint, expected_id.fingerprint);
    assert_eq!(post_id.key, expected_id.key);

    let pre_digest = result_digest(&mutation, None).unwrap();
    let post_digest = result_digest(effective, None).unwrap();
    let expected_digest = result_digest(&manual_post_splice, None).unwrap();
    assert_ne!(pre_digest, post_digest);
    assert_eq!(post_digest, expected_digest);

    // Checkpointed publications never splice, keeping require_replay digests identical.
    let replay_cp = published_checkpoint(&current, "unused");
    let unchanged = prepare_mutation(&row, &current, &mutation, Some(&replay_cp)).unwrap();
    assert!(!unchanged.spliced());
    assert_eq!(
        identity(unchanged.effective(), false, Some(&replay_cp))
            .unwrap()
            .fingerprint,
        identity(&mutation, false, Some(&replay_cp))
            .unwrap()
            .fingerprint
    );
    assert_eq!(
        result_digest(unchanged.effective(), Some(&replay_cp)).unwrap(),
        result_digest(&mutation, Some(&replay_cp)).unwrap()
    );
}

#[test]
fn non_recorder_append_and_reconnect_preserve_owner_stop_published_text() {
    let current = working_agent(1, 10);
    let cp = published_checkpoint(&current, "retained across reconnect");
    let row = row_with_checkpoint(&cp);

    // Simulate PublishConnection advancing last_seq and runtime_generation mid-turn.
    let mut after_reconnect = current.clone();
    after_reconnect.revision += 1;
    after_reconnect.conversation.runtime_generation = Some(2);
    after_reconnect.conversation.last_seq = 11;
    let mut carried_row = Document::new();
    domain::carry_checkpoint_fields(&row, &current, &after_reconnect, &mut carried_row).unwrap();

    // Simulate a second non-recorder append (e.g., OperationDeliveryChanged) advancing last_seq.
    let mut after_delivery = after_reconnect.clone();
    after_delivery.revision += 1;
    after_delivery.conversation.last_seq = 12;
    let mut latest_row = Document::new();
    domain::carry_checkpoint_fields(
        &carried_row,
        &after_reconnect,
        &after_delivery,
        &mut latest_row,
    )
    .unwrap();

    // Now owner_stop closes the turn without Conflict and splices the published message once.
    let mut stopped = after_delivery.clone();
    stopped.revision += 1;
    stopped.status = AgentStatus::Stopped;
    stopped.conversation.active_turn = None;
    stopped.conversation.last_seq = 14;
    let mut logs = vec![
        AgentLogEntry {
            agent_id: after_delivery.id.clone(),
            seq: 13,
            appended_at: NOW.into(),
            kind: AgentLogKind::TurnInterrupted { turn_sequence: 5 },
        },
        AgentLogEntry {
            agent_id: after_delivery.id.clone(),
            seq: 14,
            appended_at: NOW.into(),
            kind: AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Stopped,
            },
        },
    ];
    domain::checkpoint::finish_published_text(
        &latest_row,
        &after_delivery,
        &mut stopped,
        &mut logs,
    )
    .unwrap();
    assert_eq!(stopped.conversation.last_seq, 15);
    assert_eq!(logs.len(), 3);
    assert_eq!(
        logs[0].kind,
        AgentLogKind::AgentMessage {
            content: "retained across reconnect".into(),
        }
    );
}

#[test]
fn stale_turn_and_turn_policy_terminal_batch_rolls_over_full_segment_cleanly() {
    let head = Head {
        agent_id: "agt_seg_unit".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 9,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 10_000,
        active_count: 10_000,
        active_bytes: 2_000_000,
        previous_seal: None,
        lifetime_count: 10_000,
        lifetime_bytes: 2_000_000,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 10_000,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let entries = vec![
        AgentLogEntry {
            agent_id: AgentId("agt_seg_unit".into()),
            seq: 10_001,
            appended_at: NOW.into(),
            kind: AgentLogKind::TurnFailed {
                turn_sequence: 9_999,
                failure: TypedFailure {
                    class: "agent_turn_no_progress".into(),
                    detail: "The Agent turn ended after it stopped making progress.".into(),
                },
            },
        },
        AgentLogEntry {
            agent_id: AgentId("agt_seg_unit".into()),
            seq: 10_002,
            appended_at: NOW.into(),
            kind: AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        },
    ];
    assert!(writer_plan::needs_normal_rollover(&head, &entries, Some(9_999)).unwrap());
    let mut near = head.clone();
    near.last_seq = 9_999;
    near.projection_through = 9_999;
    near.active_count = 9_999;
    near.lifetime_count = 9_999;
    let mut single = entries[..1].to_vec();
    single[0].seq = 10_000;
    let bytes = EncodedBatch::for_turn(&near, &single, None).unwrap().rows()[0]
        .as_bytes()
        .len();
    near.active_bytes = 64 * 1024 * 1024 - bytes as i64;
    near.lifetime_bytes = near.active_bytes;
    assert!(!writer_plan::needs_normal_rollover(&near, &single, None).unwrap());
    assert!(writer_plan::needs_normal_rollover(&near, &single, Some(9_999)).unwrap());
    let batch = EncodedBatch::for_turn(&head, &entries, None).unwrap();
    let prior_leaves = digest::binary(vec![5; 10_000 * 32]);
    let plan = writer_plan::plan(
        &head,
        prior_leaves.clone(),
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        "conversation:9:10000",
    )
    .unwrap();
    let seal = plan
        .seal
        .as_ref()
        .expect("full segment must seal on rollover");
    assert_eq!((seal.ordinal, seal.start_seq, seal.end_seq), (0, 1, 10_000));
    assert_eq!(plan.head.active_ordinal, 1);
    assert_eq!(plan.head.active_start_seq, 10_001);
    assert_eq!(plan.head.active_count, 2);
    assert_eq!(plan.head.last_seq, 10_002);
    let proof = ActiveProof::successor(&head, 9, 10, &plan, &prior_leaves, batch.rows()).unwrap();
    let doc = mongodb::bson::serialize_to_document(&proof).unwrap();
    assert_eq!(doc.get_binary_generic("leaves").unwrap().len(), 64);
}
