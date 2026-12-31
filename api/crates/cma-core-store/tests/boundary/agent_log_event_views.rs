use super::{agent_log_events::assert_names, agent_log_transcript_points::facts};
use cma_core_store::agent_log_segments::{
    answer::rules::MessageRole,
    event_views::*,
    evidence::{evidence_record, key::KeySource, EvidenceRecord},
    transcript_materialize::{
        header::{End, Ending},
        messages::TranscriptEvent,
    },
};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_output_index::{AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex},
        AgentLogEntry, AgentLogEvidenceChange as Change, AgentLogKind, AgentTranscriptRole,
        AgentTurnOutcome, TypedFailure,
    },
};
use serde_json::json;

fn row(kind: &AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq: 9,
        appended_at: "at".into(),
        kind: kind.clone(),
    }
}

fn end_name(end: End<'_>) -> String {
    let ending = match end.ending {
        Ending::Completed => "completed".into(),
        Ending::Interrupted => "interrupted".into(),
        Ending::Failed { class, detail } => format!("failed {class} {detail}"),
    };
    format!("{} {ending}", end.at)
}

#[test]
fn a_start_an_owner_text_and_metadata_come_from_their_own_event() {
    assert_names(
        |kind| match turn_start(&row(kind)) {
            Some(start) => format!("{} {}", start.sequence, start.at),
            None => "none".into(),
        },
        &[("TurnStarted", "11 at")],
        "none",
    );
    let named = row(&AgentLogKind::TurnStarted {
        turn_sequence: 11,
        model: Some("model".into()),
        origin_key: Some("origin".into()),
    });
    let start = turn_start(&named).unwrap();
    assert_eq!((start.origin, start.model), (Some("origin"), Some("model")));
    assert_names(
        |kind| owner_text(kind).unwrap_or("none").into(),
        &[("OwnerMessage", "owner")],
        "none",
    );
    assert_names(
        |kind| requested_approval(kind).unwrap_or("none").into(),
        &[("ApprovalRequested", "approval")],
        "none",
    );
    assert_names(
        |kind| match turn_metadata(kind) {
            Some((turn, metadata)) => format!("{turn} {}", metadata.len()),
            None => "none".into(),
        },
        &[("TurnMetadataSet", "12 0")],
        "none",
    );
    let set = AgentLogKind::TurnMetadataSet {
        turn_sequence: 12,
        metadata: [("key".into(), "value".into())].into(),
    };
    assert_eq!(turn_metadata(&set).unwrap().1["key"], "value");
}

#[test]
fn a_transcript_takes_its_messages_from_their_own_event() {
    assert_names(
        |kind| match transcript_event(kind.clone()) {
            TranscriptEvent::Owner(text) => format!("owner: {text}"),
            TranscriptEvent::Agent(text) => format!("agent: {text}"),
            TranscriptEvent::Start(turn) => format!("start {turn}"),
            TranscriptEvent::Other => "other".into(),
        },
        &[
            ("OwnerMessage", "owner: owner"),
            ("AgentMessage", "agent: agent"),
            ("TurnStarted", "start 11"),
        ],
        "other",
    );
}

#[test]
fn an_end_is_read_as_stored() {
    assert_names(
        |kind| match turn_end(&row(kind)) {
            Some((turn, end)) => format!("{turn} {}", end_name(end)),
            None => "none".into(),
        },
        &[
            ("TurnCompleted", "13 at completed"),
            ("TurnFailed", "14 at failed class detail"),
            ("TurnInterrupted", "15 at interrupted"),
        ],
        "none",
    );
    assert_names(
        |kind| match completed_turn(&row(kind)) {
            Some((turn, at)) => format!("{turn} {at}"),
            None => "none".into(),
        },
        &[("TurnCompleted", "13 at")],
        "none",
    );
    let at = || "at".to_string();
    let failure = TypedFailure {
        class: "class".into(),
        detail: "detail".into(),
    };
    for outcome in [
        AgentTurnOutcome::Active,
        AgentTurnOutcome::Completed { at: at() },
        AgentTurnOutcome::Failed { at: at(), failure },
        AgentTurnOutcome::Interrupted { at: at() },
    ] {
        // An outcome without an expectation does not compile.
        let (ending, completed) = match &outcome {
            AgentTurnOutcome::Active => (None, None),
            AgentTurnOutcome::Completed { .. } => (Some("at completed"), Some("at")),
            AgentTurnOutcome::Failed { .. } => (Some("at failed class detail"), None),
            AgentTurnOutcome::Interrupted { .. } => (Some("at interrupted"), None),
        };
        let recorded = recorded_end(&outcome).map(end_name);
        assert_eq!(recorded.as_deref(), ending);
        assert_eq!(completed_at(&outcome), completed);
    }
}

pub(super) fn stored_tool_output() -> AgentToolOutputState {
    AgentToolOutputState {
        call_id: "call".into(),
        turn_sequence: 4,
        item_ordinal: 1,
        start_sequence: 6,
        output_sequence: None,
        terminal_sequence: None,
    }
}

/// One record of every kind, and a message of each role.
pub(super) fn every_record() -> Vec<EvidenceRecord> {
    let message = |role| EvidenceRecord::Message {
        sequence: 9,
        turn_sequence: 4,
        role,
    };
    vec![
        message(AgentTranscriptRole::Owner),
        message(AgentTranscriptRole::Agent),
        EvidenceRecord::TurnOutput {
            index: AgentTurnOutputIndex {
                agent_id: AgentId("agt_fixture".into()),
                turn_sequence: 4,
                through_sequence: 9,
                changes: 1,
                totals: Default::default(),
            },
        },
        EvidenceRecord::OutputChange {
            change: AgentOutputChange {
                turn_sequence: 4,
                ordinal: 1,
                source_sequence: 9,
                before: Default::default(),
                after: Default::default(),
                item_ordinal: 1,
                message_ordinal: None,
                tool: None,
            },
        },
        EvidenceRecord::ToolOutput {
            tool: stored_tool_output(),
        },
        EvidenceRecord::Turn {
            facts: Box::new(facts()),
        },
        EvidenceRecord::Queued {
            sequence: 9,
            consumed_by: Some(4),
        },
        EvidenceRecord::Approval {
            approval_id: "approval".into(),
            request_sequence: Some(9),
            turn_sequence: Some(4),
            epoch: 1,
        },
        EvidenceRecord::Operation {
            operation_sequence: 4,
            sequence: 9,
        },
    ]
}

#[test]
fn only_a_message_record_is_message_evidence() {
    for record in every_record() {
        // A record without an expectation does not compile.
        let expected = match &record {
            EvidenceRecord::Message { role, .. } => Some(match role {
                AgentTranscriptRole::Owner => (9, 4, "owner"),
                AgentTranscriptRole::Agent => (9, 4, "agent"),
            }),
            EvidenceRecord::TurnOutput { .. }
            | EvidenceRecord::OutputChange { .. }
            | EvidenceRecord::ToolOutput { .. }
            | EvidenceRecord::Turn { .. }
            | EvidenceRecord::Queued { .. }
            | EvidenceRecord::Approval { .. }
            | EvidenceRecord::Operation { .. } => None,
        };
        let name = format!("{record:?}");
        let read = message_evidence(Some(record)).map(|evidence| {
            let role = match evidence.role {
                MessageRole::Owner => "owner",
                MessageRole::Agent => "agent",
            };
            (evidence.sequence, evidence.turn, role)
        });
        assert_eq!(read, expected, "{name}");
    }
    assert!(message_evidence(None).is_none());
}

#[test]
fn every_change_keeps_its_key_and_its_record() {
    for change in [
        Change::Turn(Box::new(facts())),
        Change::Message {
            sequence: 21,
            turn_sequence: 22,
            role: AgentTranscriptRole::Agent,
        },
        Change::Queued {
            sequence: 23,
            consumed_by: Some(24),
        },
        Change::Approval {
            approval_id: "approval".into(),
            request_sequence: Some(25),
            turn_sequence: Some(26),
            epoch: 27,
        },
        Change::Operation {
            operation_sequence: 28,
            sequence: 29,
        },
    ] {
        // A change without an expectation does not compile.
        let (name, stored) = match &change {
            Change::Turn(facts) => (
                format!("turn {}", facts.turn_sequence),
                json!({"type":"turn","facts":facts}),
            ),
            Change::Message { .. } => (
                "message 21".into(),
                json!({"type":"message","sequence":21,"turn_sequence":22,"role":"agent"}),
            ),
            Change::Queued { .. } => (
                "queued 23".into(),
                json!({"type":"queued","sequence":23,"consumed_by":24}),
            ),
            Change::Approval { .. } => (
                "approval approval".into(),
                json!({"type":"approval","approval_id":"approval","request_sequence":25,"turn_sequence":26,"epoch":27}),
            ),
            Change::Operation { .. } => (
                "operation 28".into(),
                json!({"type":"operation","operation_sequence":28,"sequence":29}),
            ),
        };
        let (key, record) = evidence_record(change);
        let key = match key {
            KeySource::Turn(turn) => format!("turn {turn}"),
            KeySource::Message(sequence) => format!("message {sequence}"),
            KeySource::Queued(sequence) => format!("queued {sequence}"),
            KeySource::Approval(id) => format!("approval {id}"),
            KeySource::Operation(sequence) => format!("operation {sequence}"),
        };
        assert_eq!(key, name);
        assert_eq!(serde_json::to_value(record).unwrap(), stored);
    }
}
