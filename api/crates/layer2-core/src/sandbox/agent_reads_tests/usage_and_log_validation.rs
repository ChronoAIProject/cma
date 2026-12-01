use super::*;

#[tokio::test]
async fn usage_takes_generation_peaks_preserves_context_and_saturates() {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_usage",
        "wtr_usage",
        "wks_usage",
        "sbx_usage",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let agent = replace_history(
        &store,
        agent,
        vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-1".into(),
                runtime_generation: 1,
            },
            AgentLogKind::Usage {
                input_tokens: u64::MAX,
                output_tokens: u64::MAX - 5,
                context_used: 400,
                context_window: Some(1_000),
            },
            AgentLogKind::Usage {
                input_tokens: 0,
                output_tokens: 0,
                context_used: 0,
                context_window: None,
            },
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-2".into(),
                runtime_generation: 3,
            },
            AgentLogKind::Usage {
                input_tokens: 10,
                output_tokens: 20,
                context_used: 500,
                context_window: None,
            },
            AgentLogKind::Usage {
                input_tokens: 5,
                output_tokens: 10,
                context_used: 300,
                context_window: Some(2_000),
            },
        ],
        Some("conversation-2"),
        Some(3),
        None,
    )
    .await;
    let reading = service(store)
        .usage(&caller("owner", true), &agent.id)
        .await
        .unwrap();
    assert_eq!(reading.through_seq, 7);
    assert_eq!(
        reading.usage,
        AgentUsage {
            current_turn: None,
            input_tokens: u64::MAX,
            cached_input_tokens: None,
            output_tokens: u64::MAX,
            context_used: 300,
            context_window: Some(2_000),
        }
    );
}

#[tokio::test]
async fn log_validation_rejects_gaps_wrong_identity_and_uncommitted_tail() {
    #[derive(Clone, Copy)]
    enum Fault {
        Gap,
        WrongAgent,
        WrongSequence,
        Tail,
    }
    for fault in [
        Fault::Gap,
        Fault::WrongAgent,
        Fault::WrongSequence,
        Fault::Tail,
    ] {
        let store = Arc::new(InMemorySandboxStore::default());
        let mut agent = insert_hierarchy(
            &store,
            "agt_log",
            "wtr_log",
            "wks_log",
            "sbx_log",
            "owner",
            AgentStatus::Starting,
        )
        .await;
        let mut entries = vec![AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: 1,
            appended_at: NOW.into(),
            kind: AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
        }];
        if matches!(fault, Fault::Tail) {
            entries.push(AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: 2,
                appended_at: NOW.into(),
                kind: AgentLogKind::ModeChanged {
                    mode: "code".into(),
                },
            });
        } else {
            agent.conversation.last_seq = 2;
            agent.revision = 2;
            store.save_agent(1, agent.clone()).await.unwrap();
            if !matches!(fault, Fault::Gap) {
                entries.push(AgentLogEntry {
                    agent_id: if matches!(fault, Fault::WrongAgent) {
                        AgentId("agt_other".into())
                    } else {
                        agent.id.clone()
                    },
                    seq: if matches!(fault, Fault::WrongSequence) {
                        3
                    } else {
                        2
                    },
                    appended_at: NOW.into(),
                    kind: AgentLogKind::ModeChanged {
                        mode: "code".into(),
                    },
                });
            }
        }
        store.replace_agent_log_for_test(&agent.id, entries);
        assert!(matches!(
            service(store)
                .log(&caller("owner", true), &agent.id, 0, 10)
                .await,
            Err(AgentReadError::Corrupt(_))
        ));
    }
}

#[tokio::test]
async fn semantic_log_corruption_is_refused_by_every_projection() {
    let cases = vec![
        vec![AgentLogKind::ConversationGap { frames: 1 }],
        vec![AgentLogKind::OwnerMessage {
            content: "outside".into(),
        }],
        vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-1".into(),
                runtime_generation: 1,
            },
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "one".into(),
            },
            AgentLogKind::OwnerMessage {
                content: "two".into(),
            },
        ],
        vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-1".into(),
                runtime_generation: 1,
            },
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "question".into(),
            },
            AgentLogKind::TurnCompleted { turn_sequence: 4 },
        ],
        vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-1".into(),
                runtime_generation: 1,
            },
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "question".into(),
            },
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 5,
                origin_key: None,
            },
        ],
        vec![AgentLogKind::Usage {
            input_tokens: 1,
            output_tokens: 1,
            context_used: 1,
            context_window: None,
        }],
    ];
    for (index, kinds) in cases.into_iter().enumerate() {
        let store = Arc::new(InMemorySandboxStore::default());
        let id = format!("agt_semantic_{index}");
        let agent = insert_hierarchy(
            &store,
            &id,
            &format!("wtr_semantic_{index}"),
            &format!("wks_semantic_{index}"),
            &format!("sbx_semantic_{index}"),
            "owner",
            AgentStatus::Starting,
        )
        .await;
        let has_conversation = kinds
            .iter()
            .any(|kind| matches!(kind, AgentLogKind::ConversationOpened { .. }));
        let active = kinds.iter().find_map(|kind| match kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
            _ => None,
        });
        let agent = replace_history(
            &store,
            agent,
            kinds,
            has_conversation.then_some("conversation-1"),
            has_conversation.then_some(1),
            active,
        )
        .await;
        let reads = service(store);
        assert!(matches!(
            reads.transcript(&caller("owner", true), &agent.id).await,
            Err(AgentReadError::Corrupt(_))
        ));
        assert!(matches!(
            reads.usage(&caller("owner", true), &agent.id).await,
            Err(AgentReadError::Corrupt(_))
        ));
        assert!(matches!(
            reads.log(&caller("owner", true), &agent.id, 0, 10).await,
            Err(AgentReadError::Corrupt(_))
        ));
    }
}

#[tokio::test]
async fn conversation_markers_must_increase_and_match_the_aggregate() {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_generation",
        "wtr_generation",
        "wks_generation",
        "sbx_generation",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let agent = replace_history(
        &store,
        agent,
        vec![
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-1".into(),
                runtime_generation: 2,
            },
            AgentLogKind::ConversationOpened {
                conversation_id: "conversation-2".into(),
                runtime_generation: 2,
            },
        ],
        Some("conversation-2"),
        Some(2),
        None,
    )
    .await;
    assert!(matches!(
        service(store)
            .usage(&caller("owner", true), &agent.id)
            .await,
        Err(AgentReadError::Corrupt(_))
    ));

    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_identity",
        "wtr_identity",
        "wks_identity",
        "sbx_identity",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let agent = replace_history(
        &store,
        agent,
        vec![AgentLogKind::ConversationOpened {
            conversation_id: "logged".into(),
            runtime_generation: 1,
        }],
        Some("aggregate"),
        Some(1),
        None,
    )
    .await;
    assert!(matches!(
        service(store)
            .transcript(&caller("owner", true), &agent.id)
            .await,
        Err(AgentReadError::Corrupt(_))
    ));
}
