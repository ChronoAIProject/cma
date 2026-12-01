use super::*;
use layer3_adapter::{
    hosted::legacy_startup_updates,
    ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    },
    RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate,
};
use serde_json::json;

#[tokio::test]
async fn startup_usage_obeys_write_policy_through_uncertain_commit_and_replay() {
    for (enabled, retained, reported_cache) in [
        (false, false, 30),
        (false, true, 30),
        (true, true, 0),
        (true, true, 30),
    ] {
        let (store, agent, _) = working_agent().await;
        let flaky = Arc::new(LostCommitReply {
            store: store.clone(),
            fail_next: AtomicBool::new(true),
            publication_error: Default::default(),
            advance_on_read: AtomicBool::new(false),
            publish_on_commit: AtomicBool::new(false),
        });
        let recorder = DurableAgentUpdateRecorder::new(flaky).with_cached_input(enabled);
        let startup = legacy_startup_updates(
            "conversation-1",
            vec![json!({
                "sessionUpdate": "usage_update",
                "_meta": {"cma": {"usageSnapshot": {
                    "turnId": "provider-turn",
                    "inputTokens": 40,
                    "cachedInputTokens": reported_cache,
                    "outputTokens": 4,
                    "lastInputTokens": 40,
                    "lastCachedInputTokens": reported_cache,
                    "lastOutputTokens": 4,
                    "contextUsed": 44,
                    "contextWindow": 100
                }}}
            })],
        )
        .await
        .pop()
        .unwrap();
        let root = IngressBudget::new(8192);
        let plan = |bytes| AllocationPlan::new("startup usage fixture", &[bytes]).unwrap();
        let policy = IngressOwnershipPolicy::new(
            root.clone(),
            ClassBounds::new(root.capacity_bytes(), plan(1024), plan(2048)).unwrap(),
        )
        .unwrap();
        let available_at_start = root.available_bytes();
        // The plain bridge delivers the startup marker. Exercise the same
        // recorder with an additional retained owner around that usage leaf.
        let startup = match startup {
            ConversationUpdate::WithoutPromptEvidence(effect) if retained => {
                let owner = policy.reserve(IngressClass::Data, plan(4096)).unwrap();
                ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::from_admitted(
                    owner.initialize(|| *effect),
                ))
                .without_prompt_evidence()
            }
            update => update,
        };
        let ConversationUpdate::WithoutPromptEvidence(effect) = &startup else {
            panic!("startup usage must come from the bridge's activation queue");
        };
        let available_while_held = root.available_bytes();

        let source = RuntimeOutputSource {
            stream_id: "00000000-0000-0000-0000-000000000001".into(),
            cursor: 1,
            native_conversation_id: "conversation-1".into(),
            payload_sha256: "a".repeat(64),
        };
        let (ack, mut acknowledgements) = tokio::sync::mpsc::channel(1);
        let with_receipt = ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(source.clone(), ack),
            update: Some(RuntimeOutputUpdate::new(startup.clone(), true)),
        };

        // The production legacy path carries no transport receipt. Also replay
        // the same effect with a receipt to cover durable source validation.
        let mut assembly = AgentMessageAssembly::default();
        assert!(matches!(
            recorder
                .record_update(&agent.id, 1, &mut assembly, &startup, NOW.into())
                .await,
            Err(AgentConversationError::Unavailable(_))
        ));
        let original = store
            .agent_message_checkpoint(&agent.id)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            recorder
                .record_update(&agent.id, 1, &mut assembly, effect.as_ref(), NOW.into())
                .await,
            Err(AgentConversationError::InvalidState(_))
        ));
        let retried = recorder
            .record_update(&agent.id, 1, &mut assembly, &startup, NOW.into())
            .await
            .unwrap();
        assert_eq!(retried, original.outcome);
        assert_eq!(retried.appended.len(), 1);

        let replacement =
            DurableAgentUpdateRecorder::new(Arc::new(store.clone())).with_cached_input(enabled);
        let mut recovered = AgentMessageAssembly::default();
        for _ in 0..2 {
            let replay = replacement
                .record_update(&agent.id, 1, &mut recovered, &with_receipt, NOW.into())
                .await
                .unwrap();
            assert!(replay.appended.is_empty());
        }
        assert_eq!(
            store
                .agent_message_checkpoint(&agent.id)
                .await
                .unwrap()
                .unwrap()
                .output,
            Some(source.clone())
        );
        assert!(acknowledgements.try_recv().is_err());
        with_receipt
            .delivery_receipt()
            .unwrap()
            .acknowledge()
            .await
            .unwrap();
        assert_eq!(acknowledgements.try_recv().unwrap(), source);
        assert_eq!(root.available_bytes(), available_while_held);
        drop(with_receipt);
        drop(startup);
        assert_eq!(root.available_bytes(), available_at_start);

        let rows = store
            .agent_log(&agent.id, agent.conversation.last_seq, 100)
            .await
            .unwrap();
        assert_eq!(rows, retried.appended);
        let saved = store.get_agent(&agent.id).await.unwrap().unwrap();
        let usage = saved.conversation.observations.usage.unwrap();
        let turn_sequence = agent.conversation.active_turn.unwrap();
        let expected_cache = enabled.then_some(reported_cache);
        assert_eq!(usage.source_cached_input_tokens, expected_cache);
        assert_eq!(usage.cached_input_tokens, expected_cache);
        assert_eq!(
            usage.current_turn.unwrap().cached_input_tokens,
            expected_cache
        );
        assert_eq!(usage.input_tokens, 40);
        assert_eq!(usage.current_turn.unwrap().input_tokens, 40);
        assert_eq!(saved.conversation.active_turn, Some(turn_sequence));

        if !enabled {
            // Match the exact pre-cache serialization accepted by strict readers.
            assert_eq!(
                serde_json::to_value(usage).unwrap(),
                json!({
                    "conversation_id": "conversation-1",
                    "source_turn": "provider-turn",
                    "source_input": 40,
                    "source_output": 4,
                    "input_tokens": 40,
                    "output_tokens": 4,
                    "context_used": 44,
                    "context_window": 100,
                    "current_turn": {
                        "turn_sequence": turn_sequence,
                        "input_tokens": 40,
                        "output_tokens": 4
                    }
                })
            );
            assert_eq!(
                serde_json::to_value(&rows[0].kind).unwrap(),
                json!({
                    "type": "usage_updated",
                    "input_tokens": 40,
                    "output_tokens": 4,
                    "context_used": 44,
                    "context_window": 100,
                    "turn_sequence": turn_sequence,
                    "turn_input_tokens": 40,
                    "turn_output_tokens": 4
                })
            );
        } else {
            assert!(matches!(
                rows[0].kind,
                AgentLogKind::UsageUpdated {
                    cached_input_tokens,
                    turn_cached_input_tokens,
                    ..
                } if cached_input_tokens == expected_cache && turn_cached_input_tokens == expected_cache
            ));
        }
    }
}
