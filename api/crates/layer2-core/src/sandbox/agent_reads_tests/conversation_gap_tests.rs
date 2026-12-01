use super::*;

async fn gap_history(
    kinds: Vec<AgentLogKind>,
    active: Option<u64>,
) -> (Arc<InMemorySandboxStore>, Agent) {
    let store = Arc::new(InMemorySandboxStore::default());
    let current = insert_hierarchy(
        &store,
        "agt_gap",
        "wtr_gap",
        "wks_gap",
        "sbx_gap",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let current = replace_history(
        &store,
        current,
        kinds,
        Some("conversation-1"),
        Some(1),
        active,
    )
    .await;
    (store, current)
}

fn opened() -> AgentLogKind {
    AgentLogKind::ConversationOpened {
        conversation_id: "conversation-1".into(),
        runtime_generation: 1,
    }
}

fn start(turn_sequence: u64) -> AgentLogKind {
    AgentLogKind::TurnStarted {
        model: None,
        turn_sequence,
        origin_key: None,
    }
}

fn owner() -> AgentLogKind {
    AgentLogKind::OwnerMessage {
        content: "Question".into(),
    }
}

fn answer(content: &str) -> AgentLogKind {
    AgentLogKind::AgentMessage {
        content: content.into(),
    }
}

#[tokio::test]
async fn task_acceptance_is_scoped_to_the_observed_workspace_turn_after_reopen() {
    use crate::sandbox::task_acceptance::{
        TaskAcceptance, TaskAcceptanceIntent, TaskAcceptanceVerdict,
    };

    let intent: TaskAcceptanceIntent = serde_json::from_value(serde_json::json!({
        "version": 1, "action": {"type": "declare", "requirements": [
            {"id": "report", "required": true, "evidence": {"kind": "plan_step", "title": "Report"}}
        ]}
    }))
    .unwrap();
    let failure = TypedFailure {
        class: "runtime_failure".into(),
        detail: "Synthetic failure.".into(),
    };
    for (terminal, expected) in [
        (None, AgentTaskStatus::Completed),
        (
            Some(AgentLogKind::TurnFailed {
                turn_sequence: 7,
                failure,
            }),
            AgentTaskStatus::Failed,
        ),
        (
            Some(AgentLogKind::TurnInterrupted { turn_sequence: 7 }),
            AgentTaskStatus::Stopped,
        ),
        (
            Some(AgentLogKind::TurnCompleted { turn_sequence: 7 }),
            AgentTaskStatus::Completed,
        ),
    ] {
        for completed_step in [false, true] {
            let mut task = TaskAcceptance::bind(
                None,
                &intent,
                &crate::ids::AgentCommandId("cmd_report".into()),
                3,
            )
            .unwrap();
            task.observe_plan(
                3,
                &[AgentPlanStep {
                    title: "Report".into(),
                    status: if completed_step {
                        "completed"
                    } else {
                        "pending"
                    }
                    .into(),
                }],
            );
            task.conclude(3, None);
            assert_eq!(
                task.verdict == TaskAcceptanceVerdict::Succeeded,
                completed_step
            );
            let mut kinds = vec![
                opened(),
                start(3),
                owner(),
                answer("Report"),
                AgentLogKind::TurnCompleted { turn_sequence: 3 },
            ];
            if let Some(terminal) = &terminal {
                kinds.extend([start(7), owner(), terminal.clone()]);
            }
            let (store, mut agent) = gap_history(kinds, None).await;
            let summary = task.summary();
            agent.conversation.observations.task_acceptance = Some(task);
            let revision = agent.revision;
            agent.revision += 1;
            store.save_agent(revision, agent.clone()).await.unwrap();
            let reopened = HierarchyReadService::new(store.clone())
                .workspace(&caller("owner", true), &agent.workspace_id)
                .await
                .unwrap();
            assert_eq!(reopened.agents[0].task_status, expected);
            assert_eq!(
                reopened.agents[0].task_acceptance.as_ref(),
                terminal.is_none().then_some(&summary)
            );
            assert_eq!(
                store
                    .get_agent(&agent.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .conversation
                    .observations
                    .task_acceptance
                    .unwrap()
                    .summary(),
                summary
            );
        }
    }
}

#[tokio::test]
async fn task_navigation_preserves_current_turn_gap_evidence_and_resets_at_the_next_turn() {
    use crate::resource_access::ResourceOwner;
    use crate::sandbox::store::AgentProvenanceInventoryStore;
    for later_turn in [false, true] {
        let mut kinds = vec![
            opened(),
            start(3),
            owner(),
            AgentLogKind::ConversationGap { frames: 1 },
            answer("Incomplete answer"),
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
        ];
        if later_turn {
            kinds.extend([
                start(8),
                owner(),
                answer("Complete answer"),
                AgentLogKind::TurnCompleted { turn_sequence: 8 },
            ]);
        }
        let (store, current) = gap_history(kinds, None).await;
        let hierarchy = store
            .read_workspace_hierarchy(&current.workspace_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            hierarchy.task_statuses.get(&current.id),
            Some(&if later_turn {
                AgentTaskStatus::Completed
            } else {
                AgentTaskStatus::Failed
            }),
        );
        let inventory = store
            .scan_agent_provenance_inventory(
                &ResourceOwner::Person {
                    subject: current.owner.clone(),
                },
                &AgentListQuery::default(),
                &PageRequest::default(),
            )
            .await
            .unwrap();
        assert_eq!(inventory.len(), 1);
        assert_eq!(
            inventory[0].task_status,
            if later_turn {
                AgentTaskStatus::Completed
            } else {
                AgentTaskStatus::Failed
            },
        );
    }
}

#[tokio::test]
async fn selected_final_answer_rejects_current_turn_gaps_before_and_after_the_message() {
    for gap_after_answer in [false, true] {
        let mut kinds = vec![opened(), start(3), owner()];
        let gap = AgentLogKind::ConversationGap { frames: 1 };
        if !gap_after_answer {
            kinds.push(gap.clone());
        }
        kinds.push(answer("Incomplete answer"));
        if gap_after_answer {
            kinds.push(gap);
        }
        kinds.extend([
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
            start(8),
            owner(),
            answer("Later complete answer"),
            AgentLogKind::TurnCompleted { turn_sequence: 8 },
        ]);
        let (store, current) = gap_history(kinds, None).await;
        let reads = service(store);
        let caller = caller("owner", true);
        let sequence = if gap_after_answer { 5 } else { 6 };
        assert!(matches!(
            reads
                .final_answer(&caller, None, None, &current.id, sequence)
                .await,
            Err(AgentReadError::NotFound)
        ));
        let later = reads
            .final_answer(&caller, None, None, &current.id, 10)
            .await
            .unwrap();
        assert_eq!(later.turn_sequence, 8);
        assert_eq!(later.message.content, "Later complete answer");
    }
}

#[tokio::test]
async fn declared_gap_preserves_history_and_marks_only_affected_completion_incomplete() {
    let kinds = vec![
        opened(),
        start(3),
        owner(),
        answer("Earlier complete answer"),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        start(7),
        owner(),
        AgentLogKind::ConversationGap { frames: 35 },
        answer("Retained first part"),
        AgentLogKind::ConversationGap { frames: 2 },
        answer("Retained final part"),
        AgentLogKind::TurnCompleted { turn_sequence: 7 },
        start(14),
        owner(),
        answer("Later complete answer"),
        AgentLogKind::TurnCompleted { turn_sequence: 14 },
    ];
    let (store, current) = gap_history(kinds.clone(), None).await;
    let reads = service(store);
    let transcript = reads
        .transcript(&caller("owner", true), &current.id)
        .await
        .unwrap();
    assert_eq!(transcript.turns.len(), 3);
    for index in [0, 2] {
        assert!(matches!(
            transcript.turns[index].outcome,
            AgentTurnOutcome::Completed { .. }
        ));
    }
    assert_eq!(
        transcript.turns[1].agent_messages,
        ["Retained first part", "Retained final part"]
    );
    let AgentTurnOutcome::Failed { at, failure } = &transcript.turns[1].outcome else {
        panic!("missing output must not be represented as a complete response");
    };
    assert_eq!(at, NOW);
    assert_eq!(failure.class, "conversation_output_gap");
    assert!(failure
        .detail
        .starts_with("Some conversation output could not be retained."));
    let events = reads
        .log(&caller("owner", true), &current.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        events
            .into_iter()
            .skip(1)
            .map(|event| event.kind)
            .collect::<Vec<_>>(),
        kinds
    );
    reads
        .usage(&caller("owner", true), &current.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn gap_does_not_invent_a_terminal_or_replace_an_actual_failure_or_cancellation() {
    let failure = TypedFailure {
        class: "provider_failure".into(),
        detail: "Original provider failure".into(),
    };
    for terminal in [
        None,
        Some(AgentLogKind::TurnFailed {
            turn_sequence: 3,
            failure: failure.clone(),
        }),
        Some(AgentLogKind::TurnInterrupted { turn_sequence: 3 }),
    ] {
        let mut kinds = vec![
            opened(),
            start(3),
            owner(),
            AgentLogKind::ConversationGap { frames: 35 },
            answer("Retained output"),
        ];
        kinds.extend(terminal.clone());
        let (store, current) = gap_history(kinds, terminal.is_none().then_some(3)).await;
        let transcript = service(store)
            .transcript(&caller("owner", true), &current.id)
            .await
            .unwrap();
        let turn = &transcript.turns[0];
        assert_eq!(turn.agent_messages, ["Retained output"]);
        match terminal {
            None => assert_eq!(turn.outcome, AgentTurnOutcome::Active),
            Some(AgentLogKind::TurnFailed { .. }) => assert_eq!(
                turn.outcome,
                AgentTurnOutcome::Failed {
                    at: NOW.into(),
                    failure: crate::sandbox::public_agent_turn_failure(&failure)
                }
            ),
            _ => assert_eq!(
                turn.outcome,
                AgentTurnOutcome::Interrupted { at: NOW.into() }
            ),
        }
    }
}

#[tokio::test]
async fn idle_gap_remains_visible_without_failing_the_next_turn() {
    let (store, current) = gap_history(
        vec![
            opened(),
            AgentLogKind::ConversationGap { frames: 3 },
            start(4),
            owner(),
            answer("Complete answer"),
            AgentLogKind::TurnCompleted { turn_sequence: 4 },
        ],
        None,
    )
    .await;
    let transcript = service(store)
        .transcript(&caller("owner", true), &current.id)
        .await
        .unwrap();
    assert!(matches!(
        transcript.turns[0].outcome,
        AgentTurnOutcome::Completed { .. }
    ));
}

#[tokio::test]
async fn zero_and_overflowing_gap_counts_remain_corrupt() {
    for gaps in [
        vec![AgentLogKind::ConversationGap { frames: 0 }],
        vec![
            AgentLogKind::ConversationGap { frames: u64::MAX },
            AgentLogKind::ConversationGap { frames: 1 },
        ],
    ] {
        let mut kinds = vec![opened(), start(3), owner()];
        kinds.extend(gaps);
        let (store, current) = gap_history(kinds, Some(3)).await;
        assert!(matches!(
            service(store)
                .transcript(&caller("owner", true), &current.id)
                .await,
            Err(AgentReadError::Corrupt(_))
        ));
    }
}

#[tokio::test]
async fn bounded_transcript_projection_matches_the_complete_fold_and_keeps_denials() {
    let failure = TypedFailure {
        class: "provider_failure".into(),
        detail: "provider stopped".into(),
    };
    for terminal in [
        None,
        Some(AgentLogKind::TurnFailed {
            turn_sequence: 3,
            failure: failure.clone(),
        }),
        Some(AgentLogKind::TurnInterrupted { turn_sequence: 3 }),
    ] {
        let mut kinds = vec![
            opened(),
            start(3),
            AgentLogKind::TurnMetadataSet {
                turn_sequence: 3,
                metadata: [("mode".into(), "review".into())].into_iter().collect(),
            },
            owner(),
            answer("partial answer"),
            AgentLogKind::ConversationGap { frames: 1 },
        ];
        if let Some(terminal) = terminal.clone() {
            kinds.push(terminal);
        }
        let active = terminal.is_none().then_some(3);
        let (store, current) = gap_history(kinds, active).await;
        let reads = service(store);
        let complete = reads
            .transcript(&caller("owner", true), &current.id)
            .await
            .unwrap();
        let bounded = reads
            .transcript_bounded(&caller("owner", true), &current.id)
            .await
            .unwrap();
        assert_eq!(bounded, complete);
        assert_eq!(bounded.turns[0].metadata["mode"], "review");
    }

    let (store, current) = gap_history(vec![opened(), start(3), owner()], Some(3)).await;
    assert!(matches!(
        service(store)
            .transcript_bounded(&caller("owner", false), &current.id)
            .await,
        Err(AgentReadError::Forbidden)
    ));
}

#[tokio::test]
async fn bounded_usage_projection_matches_the_complete_fold_and_keeps_denials() {
    let (store, current) = gap_history(
        vec![
            opened(),
            AgentLogKind::Usage {
                input_tokens: 11,
                output_tokens: 7,
                context_used: 4,
                context_window: Some(32),
            },
            AgentLogKind::UsageUpdated {
                input_tokens: 15,
                cached_input_tokens: None,
                output_tokens: 9,
                context_used: 8,
                context_window: Some(64),
                turn_sequence: Some(3),
                turn_input_tokens: 5,
                turn_cached_input_tokens: None,
                turn_output_tokens: 3,
            },
        ],
        None,
    )
    .await;
    let reads = service(store);
    let complete = reads
        .usage(&caller("owner", true), &current.id)
        .await
        .unwrap();
    let bounded = reads
        .usage_bounded(&caller("owner", true), &current.id)
        .await
        .unwrap();
    assert_eq!(bounded, complete);
    assert!(matches!(
        reads
            .usage_bounded(&caller("owner", false), &current.id)
            .await,
        Err(AgentReadError::Forbidden)
    ));
}
