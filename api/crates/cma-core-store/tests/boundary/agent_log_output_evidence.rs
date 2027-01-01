use super::retained_decisions::agent;
use cma_core_store::agent_log_segments::{
    evidence::{Evidence, EvidenceRecord},
    projection_output::{call_id, document, fold, tool_key},
    Head, MIGRATION, READER,
};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::{
    agent_output_index::{AgentOutputTool, AgentToolOutputState, AgentTurnOutputIndex},
    store::SandboxStoreError,
    AgentLogEntry, AgentLogKind,
};
use mongodb::bson::{self, Bson, Document};

fn head(last: i64) -> Head {
    Head {
        agent_id: agent().id.to_string(),
        format_version: 1,
        incarnation: "incarnation".into(),
        revision: last,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: last,
        active_count: last,
        active_bytes: 10 * last,
        previous_seal: None,
        lifetime_count: last,
        lifetime_bytes: 10 * last,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: last,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

fn entry(seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent().id,
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind,
    }
}

fn kinds(rows: &[Document]) -> Vec<&str> {
    rows.iter()
        .map(|row| row.get_str("kind").unwrap())
        .collect()
}

#[test]
fn output_rows_follow_one_turn_and_refuse_another_record() {
    let start = entry(
        2,
        AgentLogKind::TurnStarted {
            turn_sequence: 2,
            model: None,
            origin_key: None,
        },
    );
    let call = entry(
        3,
        AgentLogKind::ToolCallStarted {
            call_id: "call".into(),
            title: "Read".into(),
            kind: "read".into(),
            status: "in_progress".into(),
        },
    );
    let finish = entry(
        4,
        AgentLogKind::ToolCallUpdated {
            call_id: "call".into(),
            status: "completed".into(),
            title: None,
            output: None,
        },
    );
    assert_eq!(call_id(&start), None);
    assert_eq!(call_id(&call), Some("call"));
    assert_eq!(call_id(&finish), Some("call"));

    let mut index = None;
    let none = fold(&head(3), &mut index, &call, AgentOutputTool::Absent).unwrap();
    assert!(none.is_empty() && index.is_none(), "no turn, no output");
    let rows = fold(&head(2), &mut index, &start, AgentOutputTool::None).unwrap();
    assert_eq!(kinds(&rows), ["turn_output"]);
    assert!(rows[0]
        .get("turn_sequence")
        .is_none_or(|v| *v == Bson::Null));

    let rows = fold(&head(3), &mut index, &call, AgentOutputTool::Absent).unwrap();
    assert_eq!(
        kinds(&rows),
        ["turn_output", "output_change", "tool_output"]
    );
    assert_eq!(rows[1].get_str("entity_key").unwrap(), "2:0");
    assert_eq!(rows[1].get_i64("turn_sequence").unwrap(), 2);
    assert_eq!(rows[1].get_i64("change_ordinal").unwrap(), 0);
    assert_eq!(rows[2].get_str("entity_key").unwrap(), tool_key(2, "call"));
    assert_output_document_budget(&rows[1]);
    let tool: AgentToolOutputState = bson::deserialize_from_document(
        rows[2]
            .get_document("record")
            .unwrap()
            .get_document("tool")
            .unwrap()
            .clone(),
    )
    .unwrap();
    assert_eq!((tool.start_sequence, tool.terminal_sequence), (3, None));

    let mut skipped = index.clone();
    let late = entry(5, finish.kind.clone());
    assert!(fold(
        &head(5),
        &mut skipped,
        &late,
        AgentOutputTool::Stored(&tool)
    )
    .is_err());
    let rows = fold(
        &head(4),
        &mut index,
        &finish,
        AgentOutputTool::Stored(&tool),
    )
    .unwrap();
    assert_eq!(
        kinds(&rows),
        ["turn_output", "output_change", "tool_output"]
    );

    let written = |last, tool: AgentToolOutputState| {
        document(&head(last), EvidenceRecord::ToolOutput { tool })
    };
    assert!(written(3, tool.clone()).is_ok());
    assert!(written(2, tool.clone()).is_err(), "a start after the Head");
    let mut early = tool;
    early.start_sequence = 1;
    assert!(written(3, early).is_err(), "a start before its turn");
    let other = AgentTurnOutputIndex {
        agent_id: AgentId("another-agent".into()),
        ..index.unwrap()
    };
    let foreign = EvidenceRecord::TurnOutput { index: other };
    assert!(document(&head(4), foreign).is_err());
    let message = EvidenceRecord::Queued {
        sequence: 1,
        consumed_by: None,
    };
    assert!(document(&head(4), message).is_err(), "no output record");
}

fn assert_output_document_budget(row: &Document) {
    const LIMIT: usize = 256 * 1024;
    let evidence: Evidence = bson::deserialize_from_document(row.clone()).unwrap();
    let EvidenceRecord::OutputChange { mut change } = evidence.record else {
        panic!("expected a tool change");
    };
    let size = bson::serialize_to_vec(row).unwrap().len();
    // The call ID appears once in a change's payload and does not enter its key.
    change
        .tool
        .as_mut()
        .unwrap()
        .call_id
        .push_str(&"x".repeat(LIMIT - size));
    let at_limit = document(
        &head(3),
        EvidenceRecord::OutputChange {
            change: change.clone(),
        },
    )
    .unwrap();
    assert_eq!(bson::serialize_to_vec(&at_limit).unwrap().len(), LIMIT);

    change.tool.as_mut().unwrap().call_id.push('x');
    let over_limit = document(&head(3), EvidenceRecord::OutputChange { change });
    assert_eq!(
        over_limit,
        Err(SandboxStoreError::Unavailable(
            "Agent output evidence exceeds its record budget".into(),
        )),
    );
}
