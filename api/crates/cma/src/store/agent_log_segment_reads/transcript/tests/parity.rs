use super::*;
use layer2_core::sandbox::{
    AgentOperationDelivery, AgentOperationKind, AgentUsage, AgentUsageReading,
};

#[tokio::test]
#[ignore = "requires a disposable replica set"]
async fn serialized_transcript_title_usage_parity_for_terminals_metadata_steering_and_generations()
{
    for outcome in [
        "completed",
        "failed",
        "interrupted",
        "gap",
        "steering",
        "active",
    ] {
        let mut kinds = vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "native".into(),
                runtime_generation: 1,
            },
            AgentLogKind::TurnStarted {
                turn_sequence: 3,
                origin_key: None,
                model: Some("model".into()),
            },
            AgentLogKind::OwnerMessage {
                content: "owner 多".repeat(1000),
            },
            AgentLogKind::TurnMetadataSet {
                turn_sequence: 3,
                metadata: [("key".into(), "value".into())].into(),
            },
            AgentLogKind::AgentMessage {
                content: "first answer".into(),
            },
        ];
        match outcome {
            "gap" => kinds.push(AgentLogKind::ConversationGap { frames: 7 }),
            "steering" => {
                kinds.push(AgentLogKind::OperationDeliveryChanged {
                    operation_sequence: 7,
                    operation: AgentOperationKind::Steer,
                    state: AgentOperationDelivery::DispatchFenced,
                });
                kinds.push(AgentLogKind::OwnerMessage {
                    content: "steer".into(),
                });
            }
            _ => {}
        }
        kinds.push(AgentLogKind::AgentMessage {
            content: "final 多".repeat(1000),
        });
        match outcome {
            "failed" => kinds.push(AgentLogKind::TurnFailed {
                turn_sequence: 3,
                failure: layer2_core::sandbox::TypedFailure {
                    class: "failed".into(),
                    detail: "detail".into(),
                },
            }),
            "interrupted" => kinds.push(AgentLogKind::TurnInterrupted { turn_sequence: 3 }),
            "active" => {}
            _ => kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 3 }),
        }
        kinds.push(AgentLogKind::Usage {
            input_tokens: 8,
            output_tokens: 13,
            context_used: 21,
            context_window: Some(200),
        });
        kinds.push(AgentLogKind::Usage {
            input_tokens: 5,
            output_tokens: 9,
            context_used: 0,
            context_window: None,
        });
        let generation = if outcome == "active" {
            1
        } else {
            kinds.push(AgentLogKind::RuntimeGenerationRetired {
                previous_generation: 1,
                runtime_generation: 2,
            });
            kinds.push(AgentLogKind::ConversationOpened {
                conversation_id: "native".into(),
                runtime_generation: 3,
            });
            kinds.push(AgentLogKind::Usage {
                input_tokens: 2,
                output_tokens: 3,
                context_used: 5,
                context_window: Some(100),
            });
            3
        };
        let (db, store, agent, entries) =
            custom(kinds, generation, (outcome == "active").then_some(3)).await;
        let full = store
            .agent_log_transcript_projection(&agent)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&full).unwrap(),
            serde_json::to_vec(&expected(&agent, &entries)).unwrap(),
            "{outcome}"
        );
        for limit in [1, 4, 32] {
            assert_eq!(
                serde_json::to_vec(&collect(&store, &agent, limit).await).unwrap(),
                serde_json::to_vec(&full).unwrap(),
                "{outcome}, {limit}"
            );
        }
        let mut session = store.client.start_session().snapshot(true).await.unwrap();
        let title =
            crate::store::agent_titles::transcript_at_snapshot(&store, &agent, &mut session)
                .await
                .unwrap();
        assert_eq!(
            serialize_title(title),
            serialize_title(AgentTitleTranscript::from_agent_log(&agent, &entries)),
            "{outcome}"
        );
        let usage = store
            .agent_log_usage_projection(&agent)
            .await
            .unwrap()
            .unwrap();
        let expected = AgentUsageReading {
            agent_id: agent.id.clone(),
            through_seq: agent.conversation.last_seq,
            usage: if generation == 1 {
                AgentUsage {
                    input_tokens: 8,
                    output_tokens: 13,
                    context_used: 21,
                    context_window: Some(200),
                    current_turn: None,
                }
            } else {
                AgentUsage {
                    input_tokens: 10,
                    output_tokens: 16,
                    context_used: 5,
                    context_window: Some(100),
                    current_turn: None,
                }
            },
        };
        assert_eq!(
            serde_json::to_vec(&usage).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a disposable replica set"]
async fn queued_turns_seek_in_numeric_order_and_do_not_repeat_the_original_owner() {
    let mut kinds = vec![AgentLogKind::ConversationOpened {
        conversation_id: "native".into(),
        runtime_generation: 1,
    }];
    for _ in 0..8 {
        let owner = kinds.len() as u64 + 2;
        kinds.push(AgentLogKind::OwnerMessage {
            content: format!("queued {owner}"),
        });
        let turn = owner + 1;
        kinds.push(AgentLogKind::TurnStarted {
            turn_sequence: turn,
            origin_key: Some(format!("queued-message:{owner}")),
            model: None,
        });
        kinds.push(AgentLogKind::AgentMessage {
            content: format!("answer {turn}"),
        });
        kinds.push(AgentLogKind::TurnCompleted {
            turn_sequence: turn,
        });
    }
    let (db, store, agent, entries) = custom(kinds, 1, None).await;
    let expected = expected(&agent, &entries);
    for limit in [1, 2, 32] {
        assert_eq!(collect(&store, &agent, limit).await, expected);
    }
    let mut session = store.client.start_session().snapshot(true).await.unwrap();
    assert_eq!(
        crate::store::agent_titles::transcript_at_snapshot(&store, &agent, &mut session)
            .await
            .unwrap(),
        None
    );
    db.drop().await.unwrap();
}

fn serialize_title(title: Option<AgentTitleTranscript>) -> Vec<u8> {
    serde_json::to_vec(&title.map(|value| {
        (
            value.turn_sequence(),
            value.owner_message().to_owned(),
            value.assistant_message().to_owned(),
        )
    }))
    .unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable replica set"]
async fn title_skips_setup_but_never_replaces_an_ineligible_first_task_turn() {
    for failed in [false, true] {
        let mut kinds = vec![AgentLogKind::ConversationOpened {
            conversation_id: "native".into(),
            runtime_generation: 1,
        }];
        for n in 0..3 {
            let turn = kinds.len() as u64 + 2;
            kinds.extend([
                AgentLogKind::TurnStarted {
                    turn_sequence: turn,
                    origin_key: None,
                    model: None,
                },
                AgentLogKind::OwnerMessage {
                    content: format!("owner {n}"),
                },
                AgentLogKind::AgentMessage {
                    content: format!("answer {n}"),
                },
                if failed && n == 1 {
                    AgentLogKind::TurnInterrupted {
                        turn_sequence: turn,
                    }
                } else {
                    AgentLogKind::TurnCompleted {
                        turn_sequence: turn,
                    }
                },
            ]);
        }
        let (db, store, agent, entries) = custom_with_setup(kinds, 1, None, true).await;
        let mut session = store.client.start_session().snapshot(true).await.unwrap();
        let title =
            crate::store::agent_titles::transcript_at_snapshot(&store, &agent, &mut session)
                .await
                .unwrap();
        assert_eq!(
            serialize_title(title.clone()),
            serialize_title(AgentTitleTranscript::from_agent_log(&agent, &entries))
        );
        assert_eq!(title.is_none(), failed);
        if let Some(title) = title {
            assert_eq!(title.owner_message(), "owner 1");
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a disposable replica set"]
async fn issued_transcript_cursor_reads_the_same_page_after_a_committed_append() {
    let mut kinds = vec![AgentLogKind::ConversationOpened {
        conversation_id: "native".into(),
        runtime_generation: 1,
    }];
    kinds.extend((3..=5).map(|_| AgentLogKind::ModeChanged {
        mode: "ready".into(),
    }));
    kinds.extend([
        AgentLogKind::TurnStarted {
            turn_sequence: 6,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
    ]);
    for seq in 8..=34 {
        kinds.push(match seq {
            28 => AgentLogKind::AgentMessage {
                content: "final answer".into(),
            },
            30 => AgentLogKind::TurnCompleted { turn_sequence: 6 },
            _ => AgentLogKind::ModeChanged {
                mode: "unchanged".into(),
            },
        });
    }
    let (db, store, agent, entries) = custom(kinds, 1, None).await;
    segments::mongo_tests::fixtures::certify_output(&store, &agent, &entries).await;
    let original = store
        .agent_log_transcript_page(&agent, &first(20))
        .await
        .unwrap()
        .unwrap();
    let cursor = original.next.unwrap();
    assert_eq!(
        (cursor.turn, cursor.after, cursor.through, cursor.limit),
        (Some(6), Some(25), Some(34), 20)
    );
    let before = store
        .agent_log_transcript_page(&agent, &cursor)
        .await
        .unwrap()
        .unwrap();
    let kind = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 5,
        operation: AgentOperationKind::SendMessage,
        state: AgentOperationDelivery::ExecutionObserved,
    };
    let publication = layer2_core::sandbox::store::AgentLogPublicationIdentity {
        key: "transcript-page-append".into(),
        fingerprint: segments::publication::request_digest(&kind)
            .unwrap()
            .bytes
            .try_into()
            .unwrap(),
        appended_at: NOW.into(),
    };
    let appended = store
        .append_agent_log_keyed(&agent.id, &publication, kind)
        .await
        .unwrap();
    let row = store
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let current = crate::store::agents::read_agent(&row).unwrap();
    assert_eq!(current.conversation.last_seq, appended.seq);
    assert_eq!(appended.seq, 35);
    let peer = MongoSandboxStore::open(&store.client, db.name())
        .await
        .unwrap();
    let expected = expected(&agent, &entries);
    let messages: Vec<_> = expected.turns[0]
        .messages
        .iter()
        .filter(|msg| msg.sequence > 25)
        .cloned()
        .collect();
    for reader in [&store, &peer, &peer] {
        let page = reader
            .agent_log_transcript_page(&current, &cursor)
            .await
            .expect("an issued cursor still reads the original transcript prefix")
            .unwrap();
        assert_eq!(page, before);
        assert_eq!(page.transcript.through_seq, 34);
        assert!(page.next.is_none());
        let turn = &page.transcript.turns[0];
        assert_eq!(turn.messages, messages);
        assert_eq!(turn.final_answer().unwrap().sequence, 28);
        assert_eq!(turn.final_answer().unwrap().content, "final answer");
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable replica set"]
async fn delayed_page_keeps_active_outcome_and_excludes_later_metadata_and_answer() {
    let mut kinds = vec![
        AgentLogKind::ConversationOpened {
            conversation_id: "native".into(),
            runtime_generation: 1,
        },
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "retained".into(),
        },
    ];
    let (before_db, before_store, active, _) = custom(kinds.clone(), 1, Some(3)).await;
    let cursor = before_store
        .agent_log_transcript_page(&active, &first(2))
        .await
        .unwrap()
        .unwrap()
        .next
        .unwrap();
    let expected = before_store
        .agent_log_transcript_page(&active, &cursor)
        .await
        .unwrap()
        .unwrap();
    kinds.extend([
        AgentLogKind::TurnMetadataSet {
            turn_sequence: 3,
            metadata: [("phase".into(), "later".into())].into(),
        },
        AgentLogKind::AgentMessage {
            content: "final answer".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
    ]);
    let (db, store, completed, _) = custom(kinds, 1, None).await;
    let page = store
        .agent_log_transcript_page(&completed, &cursor)
        .await
        .expect("later completion preserves an issued active page")
        .unwrap();
    assert_eq!(page, expected);
    let turn = &page.transcript.turns[0];
    assert_eq!(turn.outcome, layer2_core::sandbox::AgentTurnOutcome::Active);
    assert!(turn.metadata.is_empty());
    assert_eq!(turn.agent_messages, ["retained"]);
    assert!(page.next.is_none());
    let latest = collect(&store, &completed, 2).await;
    assert_eq!(
        latest.turns[0].final_answer().unwrap().content,
        "final answer"
    );
    before_db.drop().await.unwrap();
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable replica set"]
async fn complete_transcript_preserves_the_authorized_prefix_during_a_turn() {
    let mut kinds = vec![
        AgentLogKind::ConversationOpened {
            conversation_id: "native".into(),
            runtime_generation: 1,
        },
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "initial output".into(),
        },
    ];
    let (prior_db, _, prior, entries) = custom(kinds.clone(), 1, Some(3)).await;
    let original = expected(&prior, &entries);
    kinds.extend([
        AgentLogKind::TurnMetadataSet {
            turn_sequence: 3,
            metadata: [("phase".into(), "later".into())].into(),
        },
        AgentLogKind::AgentMessage {
            content: "final output".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::TurnStarted {
            turn_sequence: 9,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "next question".into(),
        },
    ]);
    let (db, store, current, entries) = custom(kinds, 1, Some(9)).await;
    let full = store
        .agent_log_transcript_projection(&prior)
        .await
        .expect("a delayed complete read returns its original active turn")
        .unwrap();
    assert_eq!(full, original);
    assert_eq!(
        store
            .agent_log_transcript_projection(&current)
            .await
            .unwrap()
            .unwrap(),
        expected(&current, &entries)
    );
    let mut foreign = prior;
    foreign.creation_key.push_str("-other");
    assert_eq!(
        store.agent_log_transcript_projection(&foreign).await,
        Err(SandboxStoreError::SequenceConflict)
    );
    prior_db.drop().await.unwrap();
    db.drop().await.unwrap();
}
