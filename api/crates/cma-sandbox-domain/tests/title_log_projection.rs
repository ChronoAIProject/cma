use cma_sandbox_domain::agent_log_records::{
    AgentLogEntry, AgentLogKind, AgentLogTerminalKind, ConversationLogEvent,
};
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_types::{AgentId, WorkspaceId, WorktreeId};

#[test]
fn projection_uses_full_messages_and_the_original_turn_sequence() {
    let log: AgentLogKind = AgentLogKind::TurnStarted {
        turn_sequence: 7,
        model: Some("model".into()),
        origin_key: Some("command:test".into()),
    };
    assert_eq!(log.conversation_log_event(), ConversationLogEvent::Start(7));
    let log: AgentLogKind = AgentLogKind::OwnerMessage {
        content: " owner ".into(),
    };
    assert_eq!(
        log.conversation_log_event(),
        ConversationLogEvent::Owner(" owner ")
    );
    let log: AgentLogKind = AgentLogKind::AgentMessage {
        content: " assistant ".into(),
    };
    assert_eq!(
        log.conversation_log_event(),
        ConversationLogEvent::Assistant(" assistant ")
    );
    let log: AgentLogKind = AgentLogKind::AgentMessageDelta {
        offset: 3,
        content: "partial".into(),
    };
    assert_eq!(log.conversation_log_event(), ConversationLogEvent::Other);
    let log: AgentLogKind = AgentLogKind::TurnCompleted { turn_sequence: 8 };
    assert_eq!(
        log.conversation_log_event(),
        ConversationLogEvent::Complete(8)
    );
    let log: AgentLogKind = AgentLogKind::TurnInterrupted { turn_sequence: 7 };
    assert_eq!(
        log.conversation_log_event(),
        ConversationLogEvent::Interrupted(7)
    );
    let failed: AgentLogKind = AgentLogKind::TurnFailed {
        turn_sequence: 7,
        failure: TypedFailure {
            class: "example".into(),
            detail: "synthetic".into(),
        },
    };
    assert_eq!(
        failed.conversation_log_event(),
        ConversationLogEvent::Failed(7)
    );
    let boundary: AgentLogKind = AgentLogKind::Created {
        workspace_id: WorkspaceId("wks_test".into()),
        worktree_id: WorktreeId("wkt_test".into()),
    };
    assert_eq!(
        boundary.conversation_log_event(),
        ConversationLogEvent::Created
    );
    let boundary: AgentLogKind = AgentLogKind::ConversationOpened {
        conversation_id: "test".into(),
        runtime_generation: 4,
    };
    assert_eq!(
        boundary.conversation_log_event(),
        ConversationLogEvent::ConversationOpened
    );
    let boundary: AgentLogKind = AgentLogKind::RuntimeGenerationRetired {
        previous_generation: 3,
        runtime_generation: 4,
    };
    assert_eq!(
        boundary.conversation_log_event(),
        ConversationLogEvent::RuntimeGenerationRetired
    );
    let boundary: AgentLogKind = AgentLogKind::ConversationGap { frames: 2 };
    assert_eq!(
        boundary.conversation_log_event(),
        ConversationLogEvent::ConversationGap
    );
    assert_eq!(
        AgentLogKind::<serde_json::Value>::Deleted.conversation_log_event(),
        ConversationLogEvent::Other
    );
}

#[test]
fn row_coordinates_and_terminal_events_keep_original_values() {
    let row = AgentLogEntry {
        agent_id: AgentId("agt_test".into()),
        seq: 17,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: AgentLogKind::<serde_json::Value>::TurnInterrupted { turn_sequence: 5 },
    };
    let source = row.row_source();
    assert_eq!(source.agent_id, &row.agent_id);
    assert_eq!(source.sequence, 17);
    assert_eq!(source.appended_at, row.appended_at);
    let terminal = row.kind.terminal_turn().unwrap();
    assert_eq!(terminal.sequence, 5);
    assert_eq!(terminal.kind, AgentLogTerminalKind::Interrupted);
    let nonterminal: AgentLogKind = AgentLogKind::Deleted;
    assert_eq!(nonterminal.terminal_turn(), None);
}

#[test]
fn answer_turn_boundaries_keep_original_classification() {
    let boundaries: [AgentLogKind; 8] = [
        AgentLogKind::Created {
            workspace_id: WorkspaceId("wks_test".into()),
            worktree_id: WorktreeId("wkt_test".into()),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "test".into(),
            runtime_generation: 1,
        },
        AgentLogKind::RuntimeGenerationRetired {
            previous_generation: 1,
            runtime_generation: 2,
        },
        AgentLogKind::ConversationGap { frames: 2 },
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            model: None,
            origin_key: None,
        },
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::TurnFailed {
            turn_sequence: 3,
            failure: TypedFailure {
                class: "example".into(),
                detail: "synthetic".into(),
            },
        },
        AgentLogKind::TurnInterrupted { turn_sequence: 3 },
    ];
    for boundary in &boundaries {
        assert!(boundary.breaks_answer_turn(), "{boundary:?}");
    }
    let within_turn: [AgentLogKind; 4] = [
        AgentLogKind::OwnerMessage {
            content: "owner".into(),
        },
        AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: "partial".into(),
        },
        AgentLogKind::AgentMessage {
            content: "complete".into(),
        },
        AgentLogKind::Deleted,
    ];
    for row in &within_turn {
        assert!(!row.breaks_answer_turn(), "{row:?}");
    }
}

#[test]
fn retained_log_defaults_keep_existing_json_tags() {
    let wire = serde_json::json!({
        "agent_id": "agt_test",
        "seq": 17,
        "appended_at": "2026-01-01T00:00:00Z",
        "kind": {"type": "turn_started", "turn_sequence": 5}
    });
    let row: AgentLogEntry = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        row.kind.conversation_log_event(),
        ConversationLogEvent::Start(5)
    );
    assert_eq!(serde_json::to_value(row).unwrap(), wire);
    let historical: AgentLogKind = AgentLogKind::Historical {
        payload: serde_json::json!({"type": "work_step_failed", "step": "other"}),
        preparation_failure: None,
    };
    assert_eq!(
        historical.conversation_log_event(),
        ConversationLogEvent::Other
    );
    assert_eq!(
        serde_json::to_value(historical).unwrap(),
        serde_json::json!({"type": "work_step_failed", "step": "other"})
    );
}

#[test]
fn answer_context_requires_order_and_signed_storage_bounds() {
    use cma_sandbox_domain::answer_context::answer_context_coordinates_valid;

    let max = i64::MAX as u64;
    for (turn, answer, allowed) in [
        (0, 0, false),
        (0, 1, false),
        (1, 1, false),
        (2, 1, false),
        (1, 2, true),
        (max - 1, max, true),
        (max - 1, max + 1, false),
        (max, max + 1, false),
        (max, u64::MAX, false),
    ] {
        assert_eq!(
            answer_context_coordinates_valid(turn, answer),
            allowed,
            "{turn}, {answer}"
        );
    }
}

#[test]
fn stored_answer_sequence_preserves_canonical_unsigned_decimal() {
    use cma_sandbox_domain::answer_context::parse_answer_sequence;

    for text in [
        "0",
        "12",
        "18446744073709551615",
        "18446744073709551616",
        "184467440737095516150",
        "",
        "00",
        "012",
        "+12",
        "-1",
        "12 ",
        " 12",
        "1_2",
        "１",
    ] {
        let original = text
            .parse::<u64>()
            .ok()
            .filter(|value| value.to_string() == text);
        assert_eq!(parse_answer_sequence(text), original, "{text:?}");
    }
    for value in (0..=1000).chain([i64::MAX as u64, u64::MAX - 1, u64::MAX]) {
        assert_eq!(parse_answer_sequence(&value.to_string()), Some(value));
    }
}
