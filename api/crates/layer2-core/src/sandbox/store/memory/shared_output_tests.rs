use super::*;

#[tokio::test]
async fn shared_output_recovers_lost_commit_without_duplicate_content_or_schema_change() {
    let (store, working, _) = working_agent().await;
    let flaky = Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(true),
        publication_error: Default::default(),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    });
    let recorder = DurableAgentUpdateRecorder::new(flaky);
    let update = retained_policy(1, Some(message_chunk("reply", "shared exact reply")), true);
    let mut assembly = AgentMessageAssembly::default();
    assert!(matches!(
        recorder
            .record_update(&working.id, 1, &mut assembly, &update, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(_))
    ));
    let uncertain = serde_json::to_value(&assembly).unwrap();
    assert!(uncertain.get("pending_update").is_none());
    recorder
        .record_update(&working.id, 1, &mut assembly, &update, NOW.into())
        .await
        .unwrap();
    assert_eq!(assembly.content, "shared exact reply");
    assert!(assembly.pending_update.is_none());
    let checkpoint = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    let encoded = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(encoded["version"], 1);
    assert_eq!(encoded["assembly"]["content"], "shared exact reply");
    let restored: AgentMessageCheckpoint = serde_json::from_value(encoded).unwrap();
    assert_eq!(restored, checkpoint);
    let replacement = DurableAgentUpdateRecorder::new(Arc::new(store.clone()));
    let mut fresh = AgentMessageAssembly::default();
    replacement
        .record_update(&working.id, 1, &mut fresh, &update, NOW.into())
        .await
        .unwrap();
    assert_eq!(fresh.content, "shared exact reply");
    replacement
        .record_update(
            &working.id,
            1,
            &mut fresh,
            &retained_policy(2, Some(turn_ended()), true),
            NOW.into(),
        )
        .await
        .unwrap();
    assert_eq!(
        messages(&store.agent_log(&working.id, 0, 200).await.unwrap()),
        ["shared exact reply"]
    );
}

#[tokio::test]
async fn shared_output_preserves_prompt_and_generation_fences_before_valid_terminal() {
    let (store, working, recorder) = working_agent().await;
    let mut assembly = AgentMessageAssembly::default();
    recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &retained_policy(1, Some(message_chunk("reply", "authorized result")), true),
            NOW.into(),
        )
        .await
        .unwrap();
    let checkpoint = store.agent_message_checkpoint(&working.id).await.unwrap();
    let current = store.get_agent(&working.id).await.unwrap().unwrap();
    let terminal = |generation, turn| {
        retained_policy(
            2,
            Some(ConversationUpdate::TurnEndedForPrompt {
                prompt_id: layer3_adapter::PromptIdentity::new("conversation-1", generation, turn),
                response: layer3_adapter::PromptResponse::new(
                    layer3_adapter::TurnStopReason::EndTurn,
                ),
            }),
            true,
        )
    };
    let turn = current.conversation.active_turn.unwrap();
    for update in [terminal(2, turn), terminal(1, turn + 1)] {
        assert!(recorder
            .record_update(&working.id, 1, &mut assembly, &update, NOW.into())
            .await
            .is_err());
        assert_eq!(
            store.agent_message_checkpoint(&working.id).await.unwrap(),
            checkpoint
        );
    }
    assert!(matches!(
        recorder
            .record_update(
                &working.id,
                2,
                &mut assembly,
                &terminal(1, turn),
                NOW.into()
            )
            .await,
        Err(AgentConversationError::StaleGeneration)
    ));
    assert_eq!(
        store.agent_message_checkpoint(&working.id).await.unwrap(),
        checkpoint
    );
    let outcome = recorder
        .record_update(
            &working.id,
            1,
            &mut assembly,
            &terminal(1, turn),
            NOW.into(),
        )
        .await
        .unwrap();
    assert!(outcome.turn_closed);
    assert_eq!(
        messages(&store.agent_log(&working.id, 0, 200).await.unwrap()),
        ["authorized result"]
    );
}

fn admitted_retained(
    policy: &layer3_adapter::ingress_budget::IngressOwnershipPolicy,
    cursor: u64,
    update: Option<ConversationUpdate>,
) -> ConversationUpdate {
    let plan =
        layer3_adapter::ingress_budget::AllocationPlan::new("admitted delivery", &[4096]).unwrap();
    let owned = policy
        .reserve(layer3_adapter::ingress_budget::IngressClass::Data, plan)
        .unwrap()
        .initialize(|| retained_policy(cursor, update, true));
    ConversationUpdate::RetainedEffect(layer3_adapter::RuntimeOutputUpdate::from_admitted(owned))
}

#[tokio::test]
async fn admitted_retained_effect_coalesces_quiet_receipts_and_unwraps_default_record_output() {
    use layer3_adapter::ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressOwnershipPolicy,
    };

    let root = IngressBudget::new(256 * 1024);
    let plan = |n| AllocationPlan::new("retained effect test", &[n]).unwrap();
    let policy = IngressOwnershipPolicy::new(
        root.clone(),
        ClassBounds::new(256 * 1024, plan(16 * 1024), plan(16 * 1024)).unwrap(),
    )
    .unwrap();
    let (store, working, _) = working_agent().await;
    let recorder = DurableAgentUpdateRecorder::with_output_policy(
        Arc::new(store.clone()),
        Arc::default(),
        None,
        false,
        false,
        Some(
            crate::sandbox::AgentOutputCoalescePolicy::new(
                std::time::Duration::from_millis(500),
                8,
            )
            .unwrap(),
        ),
    );
    let mut live = recorder.subscribe_live(&working.id).unwrap();
    let mut assembly = AgentMessageAssembly::default();

    // Two consecutive admitted quiet RetainedEffect frames must coalesce without
    // falsely triggering "flush quiet receipts before a legacy update".
    let quiet_1 = admitted_retained(&policy, 1, None);
    let commit_1 = recorder
        .record_output(&working.id, 1, &mut assembly, &quiet_1, NOW.into())
        .await
        .unwrap();
    assert!(commit_1.committed.is_none());
    assert_eq!(assembly.buffered_output().unwrap().cursor, 1);

    let quiet_2 = admitted_retained(&policy, 2, None);
    let commit_2 = recorder
        .record_output(&working.id, 1, &mut assembly, &quiet_2, NOW.into())
        .await
        .unwrap();
    assert!(commit_2.committed.is_none());
    assert_eq!(assembly.buffered_output().unwrap().cursor, 2);

    // Passive nested WithoutPromptEvidence(RetainedEffect(Said)) must still
    // publish a live fragment and flush the buffered quiet prefix atomically.
    let passive_chunk =
        ConversationUpdate::WithoutPromptEvidence(Box::new(ConversationUpdate::RetainedEffect(
            layer3_adapter::RuntimeOutputUpdate::new(message_chunk("reply", "admitted text"), true),
        )));
    let text_3 = admitted_retained(&policy, 3, Some(passive_chunk));
    let commit_3 = recorder
        .record_output(&working.id, 1, &mut assembly, &text_3, NOW.into())
        .await
        .unwrap();
    assert_eq!(commit_3.committed.as_ref().unwrap().cursor, 3);
    assert_eq!(live.try_recv().unwrap().delta, "admitted text");

    // Identified terminal wrapped in RetainedEffect closes the active turn cleanly.
    let turn = working.conversation.active_turn.unwrap();
    let terminal_4 = admitted_retained(
        &policy,
        4,
        Some(ConversationUpdate::TurnEndedForPrompt {
            prompt_id: layer3_adapter::PromptIdentity::new("conversation-1", 1, turn),
            response: layer3_adapter::PromptResponse::new(layer3_adapter::TurnStopReason::EndTurn),
        }),
    );
    let commit_4 = recorder
        .record_output(&working.id, 1, &mut assembly, &terminal_4, NOW.into())
        .await
        .unwrap();
    assert!(commit_4.outcome.turn_closed);
    assert_eq!(commit_4.committed.as_ref().unwrap().cursor, 4);
    let checkpoint = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(checkpoint.version, 1);
    assert_eq!(checkpoint.output.as_ref().unwrap().cursor, 4);
    assert_eq!(
        messages(&store.agent_log(&working.id, 0, 200).await.unwrap()),
        ["admitted text"]
    );

    // Default AgentUpdateRecorder::record_output must also unwrap RetainedEffect receipts.
    struct MinimalRecorder;
    #[async_trait::async_trait]
    impl AgentUpdateRecorder for MinimalRecorder {
        async fn record_update(
            &self,
            _: &crate::AgentId,
            _: u64,
            _: &mut AgentMessageAssembly,
            _: &ConversationUpdate,
            _: String,
        ) -> Result<crate::sandbox::AgentUpdateOutcome, AgentConversationError> {
            Ok(crate::sandbox::AgentUpdateOutcome {
                appended: Vec::new(),
                turn_closed: false,
            })
        }
    }
    let default_commit = MinimalRecorder
        .record_output(
            &working.id,
            1,
            &mut AgentMessageAssembly::default(),
            &quiet_1,
            NOW.into(),
        )
        .await
        .unwrap();
    assert_eq!(default_commit.committed.unwrap().cursor, 1);
}

#[tokio::test]
async fn borrowed_retries_preserve_exact_fingerprint_generation_and_source_without_cloning() {
    let (store, working, _) = working_agent().await;
    let flaky = Arc::new(LostCommitReply {
        store: store.clone(),
        fail_next: AtomicBool::new(true),
        publication_error: Default::default(),
        advance_on_read: AtomicBool::new(false),
        publish_on_commit: AtomicBool::new(false),
    });
    let recorder = DurableAgentUpdateRecorder::new(flaky);
    // Owned (non-shared) RuntimeOutputUpdate proves retries borrow without cloning.
    let update = retained_policy(1, Some(message_chunk("reply", "borrowed once")), false);
    let ConversationUpdate::RuntimeOutput {
        update: Some(ref inner),
        ..
    } = update
    else {
        panic!("expected owned inner update");
    };
    let original_ptr = &**inner as *const ConversationUpdate as usize;
    let mut assembly = AgentMessageAssembly::default();
    assert!(matches!(
        recorder
            .record_output(&working.id, 1, &mut assembly, &update, NOW.into())
            .await,
        Err(AgentConversationError::Unavailable(_))
    ));
    let pending = assembly
        .pending_update
        .as_ref()
        .expect("uncertain commit records pending retry identity");
    let first_fingerprint = pending.fingerprint.clone();
    assert_eq!(pending.runtime_generation, 1);

    let commit = recorder
        .record_output(&working.id, 1, &mut assembly, &update, NOW.into())
        .await
        .unwrap();
    assert_eq!(commit.committed.as_ref().unwrap().cursor, 1);
    assert!(assembly.pending_update.is_none());
    let checkpoint = store
        .agent_message_checkpoint(&working.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(checkpoint.version, 1);
    assert_eq!(checkpoint.update_fingerprint, first_fingerprint);
    assert_eq!(checkpoint.runtime_generation, 1);
    assert_eq!(checkpoint.output.as_ref().unwrap().cursor, 1);
    assert_eq!(
        &**inner as *const ConversationUpdate as usize, original_ptr,
        "borrowing through retries preserves the original allocation"
    );
}
