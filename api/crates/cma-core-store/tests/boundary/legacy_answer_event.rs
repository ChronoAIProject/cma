use cma_core_store::legacy_answer::{answer_event, answer_text, rules::AnswerEvent};
use layer2_core::sandbox::{AgentLogKind, TypedFailure};

#[test]
fn stored_events_keep_their_turns_and_boundaries() {
    let start = AgentLogKind::TurnStarted {
        turn_sequence: 41,
        origin_key: Some("command:fixture".into()),
        model: None,
    };
    assert_eq!(answer_event(&start), AnswerEvent::TurnStarted(41));
    let end = AgentLogKind::TurnCompleted { turn_sequence: 41 };
    assert_eq!(answer_event(&end), AnswerEvent::TurnCompleted(41));
    let other_boundaries = [
        AgentLogKind::Created {
            workspace_id: layer2_core::ids::WorkspaceId("wks_fixture".into()),
            worktree_id: layer2_core::ids::WorktreeId("wkt_fixture".into()),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "fixture".into(),
            runtime_generation: 4,
        },
        AgentLogKind::RuntimeGenerationRetired {
            previous_generation: 3,
            runtime_generation: 4,
        },
        AgentLogKind::ConversationGap { frames: 2 },
        AgentLogKind::TurnFailed {
            turn_sequence: 41,
            failure: TypedFailure {
                class: "fixture".into(),
                detail: "synthetic".into(),
            },
        },
        AgentLogKind::TurnInterrupted { turn_sequence: 41 },
    ];
    for kind in other_boundaries {
        assert_eq!(answer_event(&kind), AnswerEvent::Boundary);
    }
    let message = AgentLogKind::OwnerMessage {
        content: "owner".into(),
    };
    assert_eq!(answer_event(&message), AnswerEvent::Message);
    let delta = AgentLogKind::AgentMessageDelta {
        offset: 0,
        content: "not the final transcript".into(),
    };
    assert_eq!(answer_event(&delta), AnswerEvent::Other);
    assert_eq!(answer_text(&delta), None);
}

#[test]
fn every_stored_event_has_one_meaning() {
    for (name, kind) in super::agent_log_events::every_event() {
        let event = answer_event(&kind);
        match name {
            "TurnStarted" => assert!(matches!(event, AnswerEvent::TurnStarted(_))),
            "TurnCompleted" => assert!(matches!(event, AnswerEvent::TurnCompleted(_))),
            "AgentMessage" | "OwnerMessage" => assert_eq!(event, AnswerEvent::Message, "{name}"),
            "Created"
            | "ConversationOpened"
            | "RuntimeGenerationRetired"
            | "ConversationGap"
            | "TurnFailed"
            | "TurnInterrupted" => assert_eq!(event, AnswerEvent::Boundary, "{name}"),
            _ => assert_eq!(event, AnswerEvent::Other, "{name}"),
        }
    }
}

#[test]
fn only_nonblank_assistant_text_is_an_answer() {
    let owner = AgentLogKind::OwnerMessage {
        content: "owner".into(),
    };
    assert_eq!(answer_text(&owner), None);
    let blank = AgentLogKind::AgentMessage {
        content: "\u{2003}".into(),
    };
    assert_eq!(answer_text(&blank), None);
    let assistant = AgentLogKind::AgentMessage {
        content: "  final\n".into(),
    };
    assert_eq!(answer_text(&assistant), Some("  final\n"));
}
