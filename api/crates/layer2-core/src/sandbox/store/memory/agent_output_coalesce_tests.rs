use super::*;
use crate::sandbox::{AgentOutputCoalescePolicy, AgentOutputCommit};
use conversation_store::SNAPSHOT_READS;
use std::time::Duration;

fn progress(cursor: u64) -> ConversationUpdate {
    let delta = serde_json::from_value(serde_json::json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "proof",
        "_meta": {"output_delta": {"data": format!("line {cursor}")}}
    }))
    .unwrap();
    retained(cursor, Some(ConversationUpdate::Said(delta)))
}

#[tokio::test(start_paused = true)]
async fn queued_progress_cannot_skip_boundaries_or_cross_receipt_gaps() {
    let (store, working, _) = working_agent().await;
    let enabled = recorder(Arc::new(store), 4);
    let mut assembly = AgentMessageAssembly::default();
    enabled
        .record_output(&working.id, 1, &mut assembly, &progress(1), NOW.into())
        .await
        .unwrap();
    let original = assembly.clone();
    for fields in [
        serde_json::json!({"toolCallId": "other"}),
        serde_json::json!({"toolCallId": "proof", "status":"completed"}),
        serde_json::json!({"toolCallId": "proof", "title":"done"}),
        serde_json::json!({"toolCallId": "proof", "rawOutput":{"exit_code":0}}),
    ] {
        let mut value = fields;
        value["sessionUpdate"] = "tool_call_update".into();
        let changed = retained(
            2,
            Some(ConversationUpdate::Said(
                serde_json::from_value(value).unwrap(),
            )),
        );
        assert!(!assembly.retain_queued_progress(1, &changed, &progress(3)));
    }
    assert!(!assembly.retain_queued_progress(1, &progress(2), &progress(4)));
    assert!(!assembly.retain_queued_progress(1, &progress(3), &progress(4)));
    assert!(!assembly.retain_queued_progress(2, &progress(2), &progress(3)));
    assert!(!assembly.retain_queued_progress(1, &progress(2), &retained(3, Some(turn_ended()))));
    assert_eq!(assembly, original);
    tokio::time::advance(Duration::from_millis(250)).await;
    assert!(!assembly.retain_queued_progress(1, &progress(2), &progress(3)));
    assert_eq!(assembly, original);
}

#[tokio::test(start_paused = true)]
async fn ready_tool_progress_bursts_read_only_the_boundaries_across_100_recorders() {
    SNAPSHOT_READS.set(0);
    COMMIT_ATTEMPTS.set(0);
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..100 {
        tasks.spawn(async move {
            let (store, working, _) = working_agent().await;
            let enabled = recorder(
                Arc::new(LostCommitReply {
                    store: store.clone(),
                    fail_next: AtomicBool::new(false),
                    publication_error: Default::default(),
                    advance_on_read: AtomicBool::new(false),
                    publish_on_commit: AtomicBool::new(false),
                }),
                64,
            );
            let mut assembly = AgentMessageAssembly::default();
            let mut update = progress(1);
            for cursor in 1..64 {
                let next = progress(cursor + 1);
                if !assembly.retain_queued_progress(1, &update, &next) {
                    let result = enabled
                        .record_output(&working.id, 1, &mut assembly, &update, NOW.into())
                        .await
                        .unwrap();
                    assert!(result.committed.is_none());
                }
                update = next;
            }
            assert!(store
                .agent_message_checkpoint(&working.id)
                .await
                .unwrap()
                .is_none());
            let last = enabled
                .record_output(&working.id, 1, &mut assembly, &update, NOW.into())
                .await
                .unwrap();
            assert_eq!(last.committed.unwrap().cursor, 64);
            let answer = format!("reply {i}");
            record(
                enabled.as_ref(),
                &working.id,
                &mut assembly,
                65,
                Some(message_chunk("reply", &answer)),
            )
            .await;
            let closed = record(
                enabled.as_ref(),
                &working.id,
                &mut assembly,
                66,
                Some(turn_ended()),
            )
            .await;
            assert!(closed.outcome.turn_closed);
            let mut replacement = AgentMessageAssembly::default();
            record(
                enabled.as_ref(),
                &working.id,
                &mut replacement,
                66,
                Some(turn_ended()),
            )
            .await;
            let log = store.agent_log(&working.id, 0, 200).await.unwrap();
            assert_eq!(messages(&log), [answer]);
        });
    }
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
    assert_eq!(COMMIT_ATTEMPTS.get(), 300);
    assert_eq!(SNAPSHOT_READS.get(), 500);
}

fn recorder<S: crate::sandbox::store::AgentConversationUpdateStore + 'static>(
    store: Arc<S>,
    frames: usize,
) -> Arc<DurableAgentUpdateRecorder> {
    DurableAgentUpdateRecorder::with_output_policy(
        store,
        Arc::default(),
        None,
        false,
        false,
        Some(AgentOutputCoalescePolicy::new(Duration::from_millis(250), frames).unwrap()),
    )
}

async fn record(
    recorder: &dyn AgentUpdateRecorder,
    id: &AgentId,
    assembly: &mut AgentMessageAssembly,
    cursor: u64,
    update: Option<ConversationUpdate>,
) -> AgentOutputCommit {
    recorder
        .record_output(id, 1, assembly, &retained(cursor, update), NOW.into())
        .await
        .unwrap()
}

fn source_backing(source: &RuntimeOutputSource) -> [*const u8; 3] {
    [
        source.stream_id.as_ptr(),
        source.native_conversation_id.as_ptr(),
        source.payload_sha256.as_ptr(),
    ]
}

fn batch_backing(
    assembly: &AgentMessageAssembly,
) -> (
    *const crate::sandbox::conversation_recorder::coalesce::OutputState,
    [*const u8; 3],
) {
    (
        std::ptr::from_ref(assembly.output_state.as_deref().unwrap()),
        source_backing(&assembly.quiet_buffer().sources[0]),
    )
}

#[tokio::test(start_paused = true)]
async fn quiet_append_keeps_old_backing_through_growth_and_flushes_at_128() {
    let (store, working, _) = working_agent().await;
    let counted = Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: Default::default(),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    });
    let enabled = recorder(counted, 128);
    SNAPSHOT_READS.set(0);
    let mut assembly = AgentMessageAssembly::default();
    assert_eq!(
        record(enabled.as_ref(), &working.id, &mut assembly, 1, None)
            .await
            .committed,
        None
    );
    let initial_capacity = assembly.quiet_buffer().sources.capacity();
    let backing = batch_backing(&assembly);
    let deadline = assembly.output_flush_deadline();
    let mut previous_sources = vec![source_backing(assembly.buffered_output().unwrap())];
    for cursor in 2..=127 {
        assert_eq!(
            record(enabled.as_ref(), &working.id, &mut assembly, cursor, None)
                .await
                .committed,
            None
        );
        assert_eq!(batch_backing(&assembly), backing);
        assert_eq!(assembly.output_flush_deadline(), deadline);
        let sources = &assembly.quiet_buffer().sources;
        assert_eq!(sources.len(), cursor as usize);
        for (index, source) in sources.iter().enumerate() {
            assert_eq!(source.cursor, index as u64 + 1);
            if let Some(previous) = previous_sources.get(index) {
                assert_eq!(source_backing(source), *previous);
            }
        }
        previous_sources.push(source_backing(sources.last().unwrap()));
    }
    assert!(assembly.quiet_buffer().sources.capacity() > initial_capacity);
    assert_eq!(SNAPSHOT_READS.get(), 1);
    assert!(store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .is_none());
    let committed = record(enabled.as_ref(), &working.id, &mut assembly, 128, None).await;
    assert_eq!(SNAPSHOT_READS.get(), 2);
    assert_eq!(committed.committed.unwrap().cursor, 128);
    assert!(assembly.buffered_output().is_none());
    assert_eq!(
        record(enabled.as_ref(), &working.id, &mut assembly, 129, None)
            .await
            .committed,
        None
    );
    let source = enabled
        .flush_output(&working.id, 1, &mut assembly, NOW.into())
        .await
        .unwrap()
        .unwrap();
    let checkpoint = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source.cursor, 129);
    assert_eq!(checkpoint.output, Some(source));
    assert!(assembly.buffered_output().is_none());
}

#[tokio::test]
async fn default_off_commits_each_receipt_and_count_limit_commits_only_last_cursor() {
    let (store, working, disabled) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();
    for cursor in 1..=4 {
        assert_eq!(
            record(disabled.as_ref(), &working.id, &mut assembly, cursor, None)
                .await
                .committed
                .unwrap()
                .cursor,
            cursor
        );
    }
    let before = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    let enabled = recorder(Arc::new(store.clone()), 3);
    for cursor in 5..=7 {
        let result = record(enabled.as_ref(), &working.id, &mut assembly, cursor, None).await;
        let persisted = store
            .agent_message_checkpoint(&working.id)
            .await
            .unwrap()
            .unwrap();
        if cursor < 7 {
            assert_eq!(result.committed, None);
            assert_eq!(persisted, before);
        } else {
            assert_eq!(result.committed.unwrap().cursor, 7);
            assert_eq!(persisted.output.unwrap().cursor, 7);
            assert!(assembly.buffered_output().is_none());
            assert!(persisted.assembly.output_state.is_none());
        }
    }
    let immediate = recorder(Arc::new(store), 1);
    let result = record(immediate.as_ref(), &working.id, &mut assembly, 8, None).await;
    assert_eq!(result.committed.unwrap().cursor, 8);
    assert!(assembly.buffered_output().is_none());
}

#[tokio::test(start_paused = true)]
async fn reasoning_is_live_while_quiet_receipts_wait_for_timer_or_text_commit() {
    let (store, working, _) = working_agent().await;
    let enabled = recorder(Arc::new(store.clone()), 64);
    let mut live = enabled.subscribe_live(&working.id).unwrap();
    let mut assembly = AgentMessageAssembly::default();
    let thought = ConversationUpdate::Said(SessionUpdate::AgentThoughtChunk(ContentChunk::new(
        ContentBlock::from("reasoning"),
    )));
    assert!(record(
        enabled.as_ref(),
        &working.id,
        &mut assembly,
        1,
        Some(thought)
    )
    .await
    .committed
    .is_none());
    assert_eq!(live.try_recv().unwrap().delta, "reasoning");
    assert!(store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .is_none());
    let deadline = assembly.output_flush_deadline().unwrap();
    tokio::time::advance(Duration::from_millis(249)).await;
    assert!(tokio::time::Instant::now() < deadline);
    tokio::time::advance(Duration::from_millis(1)).await;
    assert_eq!(
        enabled
            .flush_output(&working.id, 1, &mut assembly, NOW.into())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        1
    );
    assert!(assembly.output_flush_deadline().is_none());
    assert!(
        record(enabled.as_ref(), &working.id, &mut assembly, 2, None)
            .await
            .committed
            .is_none()
    );
    assert_eq!(
        record(
            enabled.as_ref(),
            &working.id,
            &mut assembly,
            3,
            Some(message_chunk("reply", "answer"))
        )
        .await
        .committed
        .unwrap()
        .cursor,
        3
    );
    let saved = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.assembly.content, "answer");
    assert_eq!(saved.output.unwrap().cursor, 3);
    assert_eq!(live.try_recv().unwrap().delta, "answer");
    // An idle gap does not restart the durable-cursor clock on a new quiet frame.
    tokio::time::advance(Duration::from_millis(251)).await;
    assert_eq!(
        record(enabled.as_ref(), &working.id, &mut assembly, 4, None)
            .await
            .committed
            .unwrap()
            .cursor,
        4
    );
}

#[tokio::test]
async fn buffered_duplicates_never_ack_and_invalid_positions_are_refused() {
    let (store, working, _) = working_agent().await;
    let enabled = recorder(Arc::new(store.clone()), 64);
    let mut assembly = AgentMessageAssembly::default();
    for cursor in 1..=3 {
        assert!(
            record(enabled.as_ref(), &working.id, &mut assembly, cursor, None)
                .await
                .committed
                .is_none()
        );
    }
    for cursor in [1, 2, 3] {
        assert!(
            record(enabled.as_ref(), &working.id, &mut assembly, cursor, None)
                .await
                .committed
                .is_none()
        );
    }
    for invalid in ["hash", "digest", "stream", "gap", "conversation", "zero"] {
        let mut update = retained(if invalid == "hash" { 2 } else { 4 }, None);
        let ConversationUpdate::RuntimeOutput { receipt, .. } = &mut update else {
            unreachable!()
        };
        match invalid {
            "hash" => receipt.source.payload_sha256 = "f".repeat(64),
            "digest" => receipt.source.payload_sha256 = "x".repeat(64),
            "stream" => receipt.source.stream_id = uuid::Uuid::new_v4().to_string(),
            "gap" => receipt.source.cursor = 5,
            "conversation" => receipt.source.native_conversation_id = "other".into(),
            "zero" => receipt.source.cursor = 0,
            _ => unreachable!(),
        }
        assert!(
            matches!(
                enabled
                    .record_output(&working.id, 1, &mut assembly, &update, NOW.into())
                    .await,
                Err(AgentConversationError::Corrupt(_))
            ),
            "{invalid}"
        );
        assert_eq!(assembly.buffered_output().unwrap().cursor, 3);
    }
    assert!(store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn pending_quiet_receipts_cannot_cross_agents_or_commit_after_takeover() {
    let (store, working, _) = working_agent().await;
    let enabled = recorder(Arc::new(store.clone()), 64);
    let mut assembly = AgentMessageAssembly::default();
    record(enabled.as_ref(), &working.id, &mut assembly, 1, None).await;
    let other = AgentId("other-agent".into());
    assert_eq!(
        enabled
            .record_output(&other, 1, &mut assembly, &retained(2, None), NOW.into())
            .await,
        Err(AgentConversationError::NotFound)
    );
    assert_eq!(assembly.buffered_output().unwrap().cursor, 1);
    assert!(
        record(enabled.as_ref(), &working.id, &mut assembly, 2, None)
            .await
            .committed
            .is_none()
    );
    store
        .lock()
        .domain
        .agents
        .get_mut(&working.id)
        .unwrap()
        .conversation
        .runtime_generation = Some(2);
    assert_eq!(
        enabled
            .flush_output(&working.id, 1, &mut assembly, NOW.into())
            .await,
        Err(AgentConversationError::StaleGeneration)
    );
    assert_eq!(assembly.buffered_output().unwrap().cursor, 2);
    assert!(store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn older_durable_replay_preserves_newer_buffer_and_generation_is_fenced() {
    let (store, working, disabled) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();
    record(disabled.as_ref(), &working.id, &mut assembly, 1, None).await;
    let enabled = recorder(Arc::new(store.clone()), 64);
    record(enabled.as_ref(), &working.id, &mut assembly, 2, None).await;
    let deadline = assembly.output_flush_deadline();
    let backing = batch_backing(&assembly);
    let generation = assembly.quiet_buffer().generation;
    assert_eq!(
        record(enabled.as_ref(), &working.id, &mut assembly, 1, None)
            .await
            .committed
            .unwrap()
            .cursor,
        1
    );
    assert_eq!(assembly.buffered_output().unwrap().cursor, 2);
    assert_eq!(assembly.output_flush_deadline(), deadline);
    assert_eq!(batch_backing(&assembly), backing);
    assert_eq!(assembly.quiet_buffer().generation, generation);
    assert_eq!(
        enabled
            .record_output(
                &working.id,
                2,
                &mut assembly,
                &retained(3, None),
                NOW.into()
            )
            .await,
        Err(AgentConversationError::StaleGeneration)
    );
    assert_eq!(
        enabled
            .flush_output(&working.id, 1, &mut assembly, NOW.into())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        2
    );
}

#[tokio::test]
async fn uncertain_flush_keeps_identity_and_blocks_another_input_until_reconciled() {
    let (store, working, _) = working_agent().await;
    let flaky = Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(true),
        publication_error: Default::default(),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    });
    let enabled = recorder(flaky, 64);
    let mut assembly = AgentMessageAssembly::default();
    for cursor in 1..=3 {
        record(enabled.as_ref(), &working.id, &mut assembly, cursor, None).await;
    }
    let backing = batch_backing(&assembly);
    let deadline = assembly.output_flush_deadline();
    assert!(matches!(
        enabled
            .flush_output(&working.id, 1, &mut assembly, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(_))
    ));
    assert_eq!(assembly.buffered_output().unwrap().cursor, 3);
    assert_eq!(batch_backing(&assembly), backing);
    assert_eq!(assembly.output_flush_deadline(), deadline);
    let pending = assembly.pending_update.clone().unwrap();
    let saved = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.update_id, pending.id);
    assert!(matches!(
        enabled
            .record_output(
                &working.id,
                1,
                &mut assembly,
                &retained(4, None),
                NOW.into()
            )
            .await,
        Err(AgentConversationError::InvalidState(_))
    ));
    assert_eq!(assembly.pending_update.as_ref(), Some(&pending));
    assert_eq!(
        enabled
            .flush_output(&working.id, 1, &mut assembly, NOW.into())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        3
    );
    assert_eq!(
        store
            .agent_message_checkpoint(&working.id)
            .await
            .unwrap()
            .unwrap(),
        saved
    );
    assert!(assembly.pending_update.is_none());
    assert!(assembly.buffered_output().is_none());
}

#[tokio::test]
async fn conflict_retries_preserve_batch_and_identity_terminal_flushes() {
    let (store, working, _) = working_agent().await;
    let flaky = Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(false),
        publication_error: Default::default(),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(true),
    });
    let enabled = recorder(flaky, 64);
    let mut assembly = AgentMessageAssembly::default();
    record(enabled.as_ref(), &working.id, &mut assembly, 1, None).await;
    let terminal = ConversationUpdate::TurnEndedForPrompt {
        prompt_id: layer3_adapter::PromptIdentity::new(
            "conversation-1",
            1,
            working.conversation.active_turn.unwrap(),
        ),
        response: layer3_adapter::PromptResponse::new(layer3_adapter::TurnStopReason::EndTurn),
    };
    let result = record(
        enabled.as_ref(),
        &working.id,
        &mut assembly,
        2,
        Some(terminal),
    )
    .await;
    assert!(result.outcome.turn_closed);
    assert_eq!(result.committed.unwrap().cursor, 2);
    assert!(assembly.buffered_output().is_none());
}

#[tokio::test(start_paused = true)]
async fn cancelled_threshold_commit_keeps_quiet_batch_for_exact_retry() {
    let (store, working, disabled) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();
    record(disabled.as_ref(), &working.id, &mut assembly, 1, None).await;
    let committed = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    let enabled = recorder(
        Arc::new(LostCommitReply {
            store: store.clone(),
            fail_next: AtomicBool::new(false),
            publication_error: Default::default(),
            advance_on_read: AtomicBool::new(false),
            publish_on_commit: AtomicBool::new(false),
        }),
        2,
    );
    assert_eq!(
        record(enabled.as_ref(), &working.id, &mut assembly, 2, None)
            .await
            .committed,
        None
    );
    let backing = batch_backing(&assembly);
    let deadline = assembly.output_flush_deadline();
    let update = retained(3, None);
    {
        let mut commit = std::pin::pin!(enabled.record_output(
            &working.id,
            1,
            &mut assembly,
            &update,
            NOW.into(),
        ));
        assert!(futures_util::poll!(&mut commit).is_pending());
        assert_eq!(COMMIT_ATTEMPTS.get(), 1);
    }
    assert_eq!(batch_backing(&assembly), backing);
    assert_eq!(assembly.buffered_output().unwrap().cursor, 2);
    assert_eq!(assembly.output_flush_deadline(), deadline);
    assert_eq!(
        store.agent_message_checkpoint(&working.id).await.unwrap(),
        Some(committed)
    );
    let result = enabled
        .record_output(&working.id, 1, &mut assembly, &update, NOW.into())
        .await
        .unwrap();
    let source = result.committed.unwrap();
    assert_eq!(source.cursor, 3);
    assert_eq!(
        store
            .agent_message_checkpoint(&working.id)
            .await
            .unwrap()
            .unwrap()
            .output,
        Some(source)
    );
    assert!(assembly.buffered_output().is_none());
}

#[path = "agent_output_coalesce_recovery_tests.rs"]
mod recovery;
