use layer2_core::{
    profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort},
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind,
        AgentOperationDelivery, AgentOperationKind, AgentOrigin, AgentStatus, AgentUpdateOutcome,
        AgentWorkState, ConversationState, ExternalApprovalResolution, TypedFailure,
    },
    AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId, SubjectId,
    WorkspaceId, WorktreeId,
};
use serde_json::json;

const AT: &str = "2026-09-05T00:00:00Z";

fn agent(through: u64, active_turn: Option<u64>) -> Agent {
    Agent {
        id: AgentId("agent".into()),
        worktree_id: WorktreeId("worktree".into()),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        creation_key: "create".into(),
        creation_fingerprint: "c".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("profile".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        status: if active_turn.is_some() {
            AgentStatus::Working
        } else {
            AgentStatus::Ready
        },
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: Some("conversation".into()),
            runtime_generation: Some(1),
            last_seq: through,
            first_message: None,
            active_turn,
            turn_timeout: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(AT.into()),
        failure: None,
        title: None,
        created_at: AT.into(),
        updated_at: AT.into(),
        ready_at: Some(AT.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

fn entries(tail: Vec<AgentLogKind>) -> Vec<AgentLogEntry> {
    let mut kinds = vec![
        AgentLogKind::Created {
            workspace_id: WorkspaceId("workspace".into()),
            worktree_id: WorktreeId("worktree".into()),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation".into(),
            runtime_generation: 1,
        },
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
    ];
    kinds.extend(tail);
    kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| AgentLogEntry {
            agent_id: AgentId("agent".into()),
            seq: index as u64 + 1,
            appended_at: AT.into(),
            kind,
        })
        .collect()
}

fn active_checkpoint_receipt() -> serde_json::Value {
    let logs = entries(vec![
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "answer".into(),
        },
    ]);
    let checkpoint = AgentLogCheckpoint::empty()
        .after_append(&logs, &agent(5, Some(3)))
        .unwrap();
    assert!(checkpoint.valid);
    serde_json::to_value(checkpoint).unwrap()
}

#[test]
fn wrong_terminal_preserves_answer_evidence_in_an_untrusted_receipt() {
    let mut receipt = active_checkpoint_receipt();
    receipt["valid"] = json!(false);
    receipt["answer_turn_sequence"] = json!(1);
    receipt["answer_sequence"] = json!(2);
    let checkpoint: AgentLogCheckpoint = serde_json::from_value(receipt.clone()).unwrap();
    checkpoint.validate().unwrap();

    let terminal = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 6,
        appended_at: AT.into(),
        kind: AgentLogKind::TurnCompleted { turn_sequence: 4 },
    };
    let next = checkpoint
        .after_append(&[terminal], &agent(6, Some(3)))
        .unwrap();

    receipt["through_seq"] = json!(6);
    assert_eq!(serde_json::to_value(next).unwrap(), receipt);
}

#[test]
fn restored_steering_fence_precedes_a_matching_terminal_transition() {
    let mut receipt = active_checkpoint_receipt();
    receipt["steering_expected_sequence"] = json!(7);
    receipt["steering_fence_appended_at"] = json!(AT);
    let checkpoint: AgentLogCheckpoint = serde_json::from_value(receipt.clone()).unwrap();
    checkpoint.validate().unwrap();
    assert!(checkpoint.matches_agent(&agent(5, Some(3))));

    let terminal = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 6,
        appended_at: AT.into(),
        kind: AgentLogKind::TurnCompleted { turn_sequence: 3 },
    };
    let next = checkpoint
        .after_append(&[terminal], &agent(6, Some(3)))
        .unwrap();

    receipt["through_seq"] = json!(6);
    receipt["valid"] = json!(false);
    assert_eq!(serde_json::to_value(next).unwrap(), receipt);
}

#[test]
fn checkpoint_turn_finish_preserves_semantics() {
    use AgentLogKind::*;

    for (extra, terminal, outcome, answer) in [
        (
            vec![TurnMetadataSet {
                turn_sequence: 3,
                metadata: [("fixture".into(), "value".into())].into(),
            }],
            TurnCompleted { turn_sequence: 3 },
            "completed",
            Some(5),
        ),
        (
            vec![AgentMessage {
                content: "later answer".into(),
            }],
            TurnCompleted { turn_sequence: 3 },
            "completed",
            Some(6),
        ),
        (
            vec![AgentMessage {
                content: " \t".into(),
            }],
            TurnCompleted { turn_sequence: 3 },
            "completed",
            None,
        ),
        (
            vec![ConversationGap { frames: 1 }],
            TurnCompleted { turn_sequence: 3 },
            "failed",
            None,
        ),
        (
            vec![
                OperationDeliveryChanged {
                    operation_sequence: 6,
                    operation: AgentOperationKind::Steer,
                    state: AgentOperationDelivery::DispatchFenced,
                },
                OwnerMessage {
                    content: "steer again".into(),
                },
            ],
            TurnCompleted { turn_sequence: 3 },
            "completed",
            None,
        ),
        (
            vec![],
            TurnFailed {
                turn_sequence: 3,
                failure: TypedFailure {
                    class: "fixture".into(),
                    detail: "failure".into(),
                },
            },
            "failed",
            None,
        ),
        (
            vec![ConversationGap { frames: 2 }],
            TurnInterrupted { turn_sequence: 3 },
            "interrupted",
            None,
        ),
    ] {
        let mut tail = vec![
            OwnerMessage {
                content: "question".into(),
            },
            AgentMessage {
                content: "answer".into(),
            },
        ];
        tail.extend(extra);
        tail.push(terminal);
        let logs = entries(tail);
        let through = logs.len() as u64;
        let prefix = AgentLogCheckpoint::empty()
            .after_append(&logs[..logs.len() - 1], &agent(through - 1, Some(3)))
            .unwrap();
        assert!(prefix.valid);
        // The terminal event is applied across the public persisted checkpoint boundary.
        let prefix: AgentLogCheckpoint =
            serde_json::from_value(serde_json::to_value(prefix).unwrap()).unwrap();
        let final_agent = agent(through, None);
        let next = prefix
            .after_append(&logs[logs.len() - 1..], &final_agent)
            .unwrap();
        assert!(next.valid);
        assert!(next.matches_agent(&final_agent));
        assert_eq!(next.through_seq, through);
        assert_eq!(next.latest_turn(), Some(3));
        assert_eq!(next.active_turn_sequence, None);
        assert_eq!(next.answer_turn_sequence, answer.map(|_| 3));
        assert_eq!(next.answer_sequence, answer);
        next.validate().unwrap();
        let encoded = serde_json::to_value(&next).unwrap();
        assert_eq!(encoded["latest_outcome"], json!(outcome));
        for field in [
            "latest_message_sequence",
            "latest_message_role",
            "steering_expected_sequence",
            "steering_fence_appended_at",
        ] {
            assert_eq!(encoded.get(field), Some(&json!(null)), "{field}");
        }
        for field in [
            "active_owner_message",
            "latest_message_nonempty",
            "turn_metadata_set",
        ] {
            assert_eq!(encoded[field], json!(false), "{field}");
        }
        for field in ["active_agent_message_count", "active_gap_frames"] {
            assert_eq!(encoded[field], json!(0), "{field}");
        }
        let rebuilt = AgentLogCheckpoint::from_entries(&final_agent, &logs).unwrap();
        assert_eq!(rebuilt, next);
        AgentLogCheckpoint::validate_retained_semantics(&final_agent, &logs).unwrap();
    }

    for (owner_message, terminal_sequence, invalid_timestamp, error) in [
        (false, 3, false, "turn outcome does not match an owner turn"),
        (true, 4, false, "turn outcome does not match an owner turn"),
        (true, 4, true, "agent log timestamp is invalid"),
    ] {
        let mut tail = Vec::new();
        if owner_message {
            tail.push(OwnerMessage {
                content: "question".into(),
            });
        }
        tail.push(TurnCompleted {
            turn_sequence: terminal_sequence,
        });
        let mut logs = entries(tail);
        if invalid_timestamp {
            logs.last_mut().unwrap().appended_at = "invalid".into();
        }
        let through = logs.len() as u64;
        let final_agent = agent(through, None);
        assert!(matches!(
            AgentLogCheckpoint::validate_retained_semantics(&final_agent, &logs),
            Err(SandboxStoreError::Corrupt(detail)) if detail == error
        ));
        let next = AgentLogCheckpoint::empty()
            .after_append(&logs, &final_agent)
            .unwrap();
        assert!(!next.valid);
        assert_eq!(next.through_seq, through);
        assert_eq!(next.active_turn_sequence, Some(3));
        assert_eq!(next.answer_sequence, None);
        assert_eq!(
            serde_json::to_value(next).unwrap()["latest_outcome"],
            json!("active")
        );
    }
}

#[test]
fn checkpoint_terminal_refusal_keeps_populated_active_state() {
    use AgentLogKind::*;

    let logs = entries(vec![
        OwnerMessage {
            content: "question".into(),
        },
        AgentMessage {
            content: "answer".into(),
        },
        TurnMetadataSet {
            turn_sequence: 3,
            metadata: [("fixture".into(), "value".into())].into(),
        },
        ConversationGap { frames: 2 },
        OperationDeliveryChanged {
            operation_sequence: 8,
            operation: AgentOperationKind::Steer,
            state: AgentOperationDelivery::DispatchFenced,
        },
    ]);
    let prefix = AgentLogCheckpoint::empty()
        .after_append(&logs, &agent(8, Some(3)))
        .unwrap();
    assert!(prefix.valid);
    prefix.validate().unwrap();
    let saved = serde_json::to_value(prefix).unwrap();
    assert_eq!(saved["latest_outcome"], json!("active"));
    assert_eq!(saved["latest_message_sequence"], json!(5));
    assert_eq!(saved["latest_message_role"], json!("agent"));
    assert_eq!(saved["latest_message_nonempty"], json!(true));
    assert_eq!(saved["active_owner_message"], json!(true));
    assert_eq!(saved["active_agent_message_count"], json!(1));
    assert_eq!(saved["active_gap_frames"], json!(2));
    assert_eq!(saved["turn_metadata_set"], json!(true));
    assert_eq!(saved["steering_expected_sequence"], json!(9));
    assert_eq!(saved["steering_fence_appended_at"], json!(AT));
    let prefix: AgentLogCheckpoint = serde_json::from_value(saved.clone()).unwrap();

    let mut expected_refusal = saved.clone();
    expected_refusal["valid"] = json!(false);
    expected_refusal["through_seq"] = json!(9);

    // An untrusted receipt can carry a prior answer and an active steering
    // fence together. A terminal refusal preserves both kinds of evidence.
    let mut untrusted = saved.clone();
    untrusted["valid"] = json!(false);
    untrusted["answer_turn_sequence"] = json!(1);
    untrusted["answer_sequence"] = json!(2);
    let untrusted_prefix: AgentLogCheckpoint = serde_json::from_value(untrusted.clone()).unwrap();
    untrusted_prefix.validate().unwrap();
    untrusted["through_seq"] = json!(9);
    let receipts = [
        (&prefix, &expected_refusal),
        (&untrusted_prefix, &untrusted),
    ];

    for (kind, appended_at, error) in [
        (
            TurnCompleted { turn_sequence: 4 },
            "invalid",
            "agent log timestamp is invalid",
        ),
        (
            TurnCompleted { turn_sequence: 4 },
            AT,
            "turn outcome does not match an owner turn",
        ),
        (
            TurnFailed {
                turn_sequence: 4,
                failure: TypedFailure {
                    class: "fixture".into(),
                    detail: "failure".into(),
                },
            },
            AT,
            "turn outcome does not match an owner turn",
        ),
        (
            TurnInterrupted { turn_sequence: 4 },
            AT,
            "turn outcome does not match an owner turn",
        ),
    ] {
        let terminal = AgentLogEntry {
            agent_id: AgentId("agent".into()),
            seq: 9,
            appended_at: appended_at.into(),
            kind,
        };
        let mut retained = logs.clone();
        retained.push(terminal.clone());
        assert!(matches!(
            AgentLogCheckpoint::validate_retained_semantics(&agent(9, Some(3)), &retained),
            Err(SandboxStoreError::Corrupt(detail)) if detail == error
        ));
        for (checkpoint, expected) in receipts {
            let refused = checkpoint
                .after_append(std::slice::from_ref(&terminal), &agent(9, Some(3)))
                .unwrap();
            assert_eq!(&serde_json::to_value(refused).unwrap(), expected);
        }
    }

    // At the incremental checkpoint boundary, a matching terminal clears the
    // active steering fence as part of the terminal transition.
    let terminal = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 9,
        appended_at: AT.into(),
        kind: TurnCompleted { turn_sequence: 3 },
    };
    let finished = prefix
        .after_append(std::slice::from_ref(&terminal), &agent(9, None))
        .unwrap();
    assert!(finished.valid);
    finished.validate().unwrap();
    let finished = serde_json::to_value(finished).unwrap();
    let mut expected_finished = saved;
    expected_finished["through_seq"] = json!(9);
    expected_finished["latest_outcome"] = json!("failed");
    for field in [
        "active_turn_sequence",
        "answer_turn_sequence",
        "answer_sequence",
        "latest_message_sequence",
        "latest_message_role",
        "steering_expected_sequence",
        "steering_fence_appended_at",
    ] {
        expected_finished[field] = json!(null);
    }
    for field in [
        "active_owner_message",
        "latest_message_nonempty",
        "turn_metadata_set",
    ] {
        expected_finished[field] = json!(false);
    }
    for field in ["active_agent_message_count", "active_gap_frames"] {
        expected_finished[field] = json!(0);
    }
    assert_eq!(finished, expected_finished);
}

#[test]
fn terminal_success_replaces_or_clears_stale_answer_evidence() {
    use AgentLogKind::*;

    let mut receipt = active_checkpoint_receipt();
    receipt["valid"] = json!(false);
    receipt["answer_turn_sequence"] = json!(1);
    receipt["answer_sequence"] = json!(2);
    let checkpoint: AgentLogCheckpoint = serde_json::from_value(receipt).unwrap();

    for (kind, outcome, answer_turn, answer) in [
        (
            TurnCompleted { turn_sequence: 3 },
            "completed",
            Some(3),
            Some(5),
        ),
        (
            TurnFailed {
                turn_sequence: 3,
                failure: TypedFailure {
                    class: "fixture".into(),
                    detail: "failure".into(),
                },
            },
            "failed",
            None,
            None,
        ),
        (
            TurnInterrupted { turn_sequence: 3 },
            "interrupted",
            None,
            None,
        ),
    ] {
        let terminal = AgentLogEntry {
            agent_id: AgentId("agent".into()),
            seq: 6,
            appended_at: AT.into(),
            kind,
        };
        let next = checkpoint
            .after_append(&[terminal], &agent(6, None))
            .unwrap();
        assert!(!next.valid);
        assert_eq!(next.through_seq, 6);
        assert_eq!(next.active_turn_sequence, None);
        assert_eq!(next.answer_turn_sequence, answer_turn);
        assert_eq!(next.answer_sequence, answer);
        let encoded = serde_json::to_value(next).unwrap();
        assert_eq!(encoded["latest_outcome"], json!(outcome));
    }
}

#[test]
fn terminal_completion_uses_zero_for_absent_agent_message_sequence() {
    let mut receipt = active_checkpoint_receipt();
    receipt["valid"] = json!(false);
    receipt["latest_message_sequence"] = json!(null);
    let checkpoint: AgentLogCheckpoint = serde_json::from_value(receipt).unwrap();
    checkpoint.validate().unwrap();

    let terminal = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 6,
        appended_at: AT.into(),
        kind: AgentLogKind::TurnCompleted { turn_sequence: 3 },
    };
    let final_agent = agent(6, None);
    let next = checkpoint.after_append(&[terminal], &final_agent).unwrap();
    assert!(!next.valid);
    assert_eq!(next.through_seq, 6);
    assert_eq!(next.active_turn_sequence, None);
    assert_eq!(next.answer_turn_sequence, Some(3));
    assert_eq!(next.answer_sequence, Some(0));
    let encoded = serde_json::to_value(&next).unwrap();
    assert_eq!(encoded["latest_outcome"], json!("completed"));
    assert_eq!(encoded["latest_message_role"], json!(null));
    assert!(next.matches_agent(&final_agent));
}

#[test]
fn noncontiguous_terminal_returns_sequence_conflict_before_semantic_refusal() {
    let mut logs = entries(vec![AgentLogKind::OwnerMessage {
        content: "question".into(),
    }]);
    let checkpoint = AgentLogCheckpoint::empty()
        .after_append(&logs, &agent(4, Some(3)))
        .unwrap();
    assert!(checkpoint.valid);
    let terminal = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 6,
        appended_at: "invalid".into(),
        kind: AgentLogKind::TurnCompleted { turn_sequence: 2 },
    };
    assert!(matches!(
        checkpoint.after_append(std::slice::from_ref(&terminal), &agent(6, Some(3))),
        Err(SandboxStoreError::SequenceConflict)
    ));
    logs.push(terminal);
    assert!(matches!(
        AgentLogCheckpoint::validate_retained_semantics(&agent(6, Some(3)), &logs),
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert!(matches!(
        AgentLogCheckpoint::from_entries(&agent(6, Some(3)), &logs),
        Err(SandboxStoreError::SequenceConflict)
    ));
}

#[test]
fn active_checkpoint_gap_accepts_exact_maximum_and_refuses_overflow() {
    let logs = entries(vec![
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::ConversationGap {
            frames: u64::MAX - 1,
        },
        AgentLogKind::ConversationGap { frames: 1 },
    ]);
    let checkpoint = AgentLogCheckpoint::empty()
        .after_append(&logs, &agent(6, Some(3)))
        .unwrap();
    assert!(checkpoint.valid);
    let saved = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(saved["active_gap_frames"], json!(u64::MAX));
    assert_eq!(
        AgentLogCheckpoint::from_entries(&agent(6, Some(3)), &logs).unwrap(),
        checkpoint
    );

    for (frames, detail) in [
        (0, "invalid conversation gap"),
        (1, "agent conversation gap count overflowed"),
    ] {
        let gap = AgentLogEntry {
            agent_id: AgentId("agent".into()),
            seq: 7,
            appended_at: AT.into(),
            kind: AgentLogKind::ConversationGap { frames },
        };
        let next = checkpoint
            .after_append(std::slice::from_ref(&gap), &agent(7, Some(3)))
            .unwrap();
        let mut expected = saved.clone();
        expected["through_seq"] = json!(7);
        expected["valid"] = json!(false);
        assert_eq!(serde_json::to_value(next).unwrap(), expected);

        let mut retained = logs.clone();
        retained.push(gap);
        assert!(matches!(
            AgentLogCheckpoint::validate_retained_semantics(&agent(7, Some(3)), &retained),
            Err(SandboxStoreError::Corrupt(actual)) if actual == detail
        ));
        let rebuilt = AgentLogCheckpoint::from_entries(&agent(7, Some(3)), &retained).unwrap();
        assert_eq!(serde_json::to_value(rebuilt).unwrap(), expected);
    }

    let terminal = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 7,
        appended_at: AT.into(),
        kind: AgentLogKind::TurnCompleted { turn_sequence: 3 },
    };
    let next = checkpoint
        .after_append(&[terminal], &agent(7, None))
        .unwrap();
    assert!(next.valid);
    let next = serde_json::to_value(next).unwrap();
    assert_eq!(next["active_gap_frames"], json!(0));
    assert_eq!(next["latest_outcome"], json!("failed"));
    assert_eq!(next["answer_sequence"], json!(null));
}

#[test]
fn full_history_requires_the_steering_owner_even_at_the_expected_sequence() {
    use AgentLogKind::*;

    let logs = entries(vec![
        OwnerMessage {
            content: "question".into(),
        },
        AgentMessage {
            content: "answer".into(),
        },
        OperationDeliveryChanged {
            operation_sequence: 6,
            operation: AgentOperationKind::Steer,
            state: AgentOperationDelivery::DispatchFenced,
        },
        TurnCompleted { turn_sequence: 3 },
    ]);
    let final_agent = agent(7, None);
    let incremental = AgentLogCheckpoint::empty()
        .after_append(&logs, &final_agent)
        .unwrap();
    assert!(incremental.valid);
    assert_eq!(incremental.answer_turn_sequence, Some(3));
    assert_eq!(incremental.answer_sequence, Some(5));

    let rebuilt = AgentLogCheckpoint::from_entries(&final_agent, &logs).unwrap();
    assert!(!rebuilt.valid);
    assert_eq!(rebuilt.through_seq, 7);
    assert_eq!(rebuilt.answer_context(), incremental.answer_context());
    assert!(matches!(
        AgentLogCheckpoint::validate_retained_semantics(&final_agent, &logs),
        Err(SandboxStoreError::Corrupt(detail)) if detail == "command ledger is corrupt"
    ));
}

#[test]
fn positive_gap_before_conversation_refuses_without_changing_checkpoint_evidence() {
    let mut logs = entries(vec![]);
    logs.truncate(1);
    let mut current = agent(1, None);
    current.conversation.conversation_id = None;
    current.conversation.runtime_generation = None;
    let checkpoint = AgentLogCheckpoint::empty()
        .after_append(&logs, &current)
        .unwrap();
    assert!(checkpoint.valid);
    assert!(checkpoint.matches_agent(&current));

    let gap = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: 2,
        appended_at: AT.into(),
        kind: AgentLogKind::ConversationGap { frames: 1 },
    };
    current.conversation.last_seq = 2;
    let next = checkpoint
        .after_append(std::slice::from_ref(&gap), &current)
        .unwrap();
    let mut expected = serde_json::to_value(&checkpoint).unwrap();
    expected["through_seq"] = json!(2);
    expected["valid"] = json!(false);
    assert_eq!(serde_json::to_value(next).unwrap(), expected);

    logs.push(gap);
    let rebuilt = AgentLogCheckpoint::from_entries(&current, &logs).unwrap();
    assert_eq!(serde_json::to_value(rebuilt).unwrap(), expected);
    assert!(matches!(
        AgentLogCheckpoint::validate_retained_semantics(&current, &logs),
        Err(SandboxStoreError::Corrupt(detail)) if detail == "invalid conversation gap"
    ));
}

#[test]
fn idle_gap_preserves_the_completed_answer_at_the_checkpoint_boundary() {
    use AgentLogKind::*;

    let logs = entries(vec![
        OwnerMessage {
            content: "question".into(),
        },
        AgentMessage {
            content: "answer".into(),
        },
        TurnCompleted { turn_sequence: 3 },
    ]);
    let checkpoint = AgentLogCheckpoint::empty()
        .after_append(&logs, &agent(6, None))
        .unwrap();
    assert!(checkpoint.valid);
    assert_eq!(checkpoint.answer_turn_sequence, Some(3));
    assert_eq!(checkpoint.answer_sequence, Some(5));
    let saved = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(saved["active_gap_frames"], json!(0));
    let restored: AgentLogCheckpoint = serde_json::from_value(saved.clone()).unwrap();
    restored.validate().unwrap();

    let final_agent = agent(7, None);
    for (frames, valid) in [(u64::MAX, true), (0, false)] {
        let gap = AgentLogEntry {
            agent_id: final_agent.id.clone(),
            seq: 7,
            appended_at: AT.into(),
            kind: ConversationGap { frames },
        };
        let next = restored
            .after_append(std::slice::from_ref(&gap), &final_agent)
            .unwrap();
        let mut expected = saved.clone();
        expected["through_seq"] = json!(7);
        expected["valid"] = json!(valid);
        assert_eq!(serde_json::to_value(next).unwrap(), expected);

        let mut retained = logs.clone();
        retained.push(gap);
        let rebuilt = AgentLogCheckpoint::from_entries(&final_agent, &retained).unwrap();
        assert_eq!(serde_json::to_value(rebuilt).unwrap(), expected);
        let audit = AgentLogCheckpoint::validate_retained_semantics(&final_agent, &retained);
        if valid {
            audit.unwrap();
        } else {
            assert!(matches!(
                audit,
                Err(SandboxStoreError::Corrupt(detail)) if detail == "invalid conversation gap"
            ));
        }
    }
}

#[test]
fn only_the_exact_active_turn_completion_counts_anywhere_in_the_append() {
    let previous = agent(5, Some(3));
    let entry = |agent_id: AgentId, kind| AgentLogEntry {
        agent_id,
        seq: 6,
        appended_at: AT.into(),
        kind,
    };
    let foreign = entry(
        AgentId("another-agent".into()),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
    );
    let wrong_turn = entry(
        previous.id.clone(),
        AgentLogKind::TurnCompleted { turn_sequence: 4 },
    );
    let non_completions = [
        AgentLogKind::TurnFailed {
            turn_sequence: 3,
            failure: TypedFailure {
                class: "fixture".into(),
                detail: "failed".into(),
            },
        },
        AgentLogKind::TurnInterrupted { turn_sequence: 3 },
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::TurnMetadataSet {
            turn_sequence: 3,
            metadata: Default::default(),
        },
        AgentLogKind::ExternalApprovalRequested {
            approval_id: "approval".into(),
            provider: "provider".into(),
            turn_sequence: 3,
            revision: 1,
            waiting_since: AT.into(),
            deadline_at: AT.into(),
        },
        AgentLogKind::ExternalApprovalResolved {
            approval_id: "approval".into(),
            provider: "provider".into(),
            turn_sequence: 3,
            revision: 2,
            resolution: ExternalApprovalResolution::Approved,
        },
        AgentLogKind::UsageUpdated {
            input_tokens: 1,
            output_tokens: 1,
            context_used: 2,
            context_window: Some(20),
            turn_sequence: Some(3),
            turn_input_tokens: 1,
            turn_output_tokens: 1,
        },
        AgentLogKind::Historical {
            payload: json!({"type": "turn_completed", "turn_sequence": 3}),
            preparation_failure: None,
        },
    ]
    .map(|kind| entry(previous.id.clone(), kind));
    let exact = entry(
        previous.id.clone(),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
    );
    let refused = [foreign, wrong_turn]
        .into_iter()
        .chain(non_completions)
        .collect::<Vec<_>>();
    for appended in std::iter::once(vec![]).chain(refused.iter().cloned().map(|row| vec![row])) {
        let outcome = AgentUpdateOutcome {
            appended,
            turn_closed: true,
        };
        assert_eq!(
            outcome.completed_turn(&previous),
            None,
            "{:?}",
            outcome.appended
        );
    }
    for index in 0..=refused.len() {
        let mut appended = refused.clone();
        appended.insert(index, exact.clone());
        for (position, entry) in appended.iter_mut().enumerate() {
            entry.seq += position as u64;
        }
        let outcome = AgentUpdateOutcome {
            appended,
            turn_closed: true,
        };
        assert_eq!(outcome.completed_turn(&previous), Some(3));
        assert_eq!(outcome.completed_turn(&agent(5, None)), None);
        let unclosed = AgentUpdateOutcome {
            turn_closed: false,
            ..outcome
        };
        assert_eq!(unclosed.completed_turn(&previous), None);
    }
}
