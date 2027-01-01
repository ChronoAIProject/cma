use cma_core_store::{
    agent_log_codec::log_document,
    agent_task_status::activity::{lookups, read},
};
use layer2_core::sandbox::{
    store::SandboxStoreError, task_activity::TASK_ACTIVITY_TYPES, Agent, AgentLogEntry,
    AgentLogKind,
};
use mongodb::bson::{doc, Bson, Document};

const STARTED: &str = "2026-09-05T00:31:00Z";
const COMPLETED: &str = "2026-09-05T00:32:00Z";

fn agent() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 9;
    agent.conversation.active_turn = None;
    agent
}

fn full(agent: &Agent, seq: u64, at: &str, kind: AgentLogKind) -> Document {
    log_document(&AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: at.into(),
        kind,
    })
    .unwrap()
}

fn started(turn_sequence: u64) -> AgentLogKind {
    AgentLogKind::TurnStarted {
        turn_sequence,
        model: None,
        origin_key: None,
    }
}

/// A completed turn 5 at sequence 8 with its start and without a gap.
fn row(agent: &Agent) -> Document {
    doc! {
        "last_seq": 9_i64,
        "activity": [full(agent, 8, COMPLETED, AgentLogKind::TurnCompleted { turn_sequence: 5 })],
        "activity_gap": [],
        "activity_start": [full(agent, 5, STARTED, started(5))],
    }
}

fn activity(agent: &Agent, row: &Document) -> Option<String> {
    read(agent, row).unwrap().0
}

fn changed(agent: &Agent, field: &str, value: impl Into<Bson>) -> Document {
    let mut row = row(agent);
    row.insert(field, value);
    row
}

#[test]
fn evidence_from_another_head_is_ignored() {
    let agent = agent();
    assert_eq!(activity(&agent, &row(&agent)).as_deref(), Some(COMPLETED));
    for head in [Bson::Int64(8), Bson::Int64(10), Bson::Int32(9), Bson::Null] {
        assert_eq!(
            read(&agent, &changed(&agent, "last_seq", head)),
            Ok((None, None))
        );
    }
    let mut large = agent;
    large.conversation.last_seq = u64::MAX;
    assert!(matches!(
        read(&large, &doc! {}),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn a_damaged_lookup_leaves_the_activity_unknown() {
    let agent = agent();
    let known = |row: &Document| activity(&agent, row).is_some();
    let start = full(&agent, 5, STARTED, started(5));
    let mut moved = start.clone();
    moved.insert("seq", 6_i64);
    let mut renamed = start.clone();
    renamed.insert("_id", "another");
    let mut foreign = start.clone();
    foreign.insert("agent_id", "another");
    for value in [
        Bson::Null,
        Bson::from(vec![Bson::Int64(1)]),
        Bson::from(vec![doc! {"invalid": true}]),
        Bson::from(vec![start.clone(), start.clone()]),
        Bson::from(vec![moved]),
        Bson::from(vec![renamed]),
        Bson::from(vec![foreign]),
    ] {
        for field in ["activity", "activity_gap", "activity_start"] {
            assert!(
                !known(&changed(&agent, field, value.clone())),
                "{field}: {value}"
            );
        }
    }
    assert!(!known(&changed(&agent, "activity", Vec::<Bson>::new())));

    // A readable gap hides the activity only when it lies after the start.
    let gap = |seq| {
        let mut row = full(&agent, seq, STARTED, started(1));
        row.insert(
            "record",
            doc! {"agent_id": agent.id.as_str(), "seq": seq as i64, "appended_at": STARTED,
            "kind": {"type": "conversation_gap"}},
        );
        changed(&agent, "activity_gap", vec![row])
    };
    assert!(known(&gap(4)) && !known(&gap(6)));
}

#[test]
fn only_the_active_turn_reports_its_start() {
    let mut agent = agent();
    let with = |agent: &Agent, full: Document| {
        let row = changed(agent, "activity_start", vec![doc! {"full_start": full}]);
        read(agent, &row).unwrap().1
    };
    let start = full(&agent, 5, STARTED, started(5));
    assert_eq!(with(&agent, start.clone()), None);
    agent.conversation.active_turn = Some(5);
    assert_eq!(with(&agent, start.clone()).as_deref(), Some(STARTED));
    // The projected header alone does not name the start.
    assert_eq!(read(&agent, &row(&agent)).unwrap().1, None);
    assert_eq!(with(&agent, full(&agent, 5, STARTED, started(4))), None);
    assert_eq!(with(&agent, full(&agent, 10, STARTED, started(5))), None);
    let completed = AgentLogKind::TurnCompleted { turn_sequence: 5 };
    assert_eq!(with(&agent, full(&agent, 5, STARTED, completed)), None);
    let mut another = agent.clone();
    another.id = layer2_core::ids::AgentId("another".into());
    assert_eq!(with(&agent, full(&another, 5, STARTED, started(5))), None);
}

#[test]
fn the_lookups_return_one_small_row_each() {
    let lookups = lookups();
    let stage = |at: usize| lookups[at].get_document("$lookup").unwrap();
    let projection = doc! {"_id": 1, "document_schema_version": 1, "agent_id": 1, "seq": 1,
    "record.agent_id": 1, "record.seq": 1, "record.appended_at": 1,
    "record.kind.type": 1, "record.kind.turn_sequence": 1};
    let mut start = projection.clone();
    start.insert(
        "full_start",
        doc! {"$cond": [{"$and": [
            {"$ne": ["$$active_turn", Bson::Null]},
            {"$eq": ["$record.kind.turn_sequence", "$$active_turn"]},
            {"$lte": [{"$bsonSize": "$$ROOT"}, 2032]},
        ]}, "$$ROOT", "$$REMOVE"]},
    );
    for (at, name, types, projection) in [
        (0, "activity", TASK_ACTIVITY_TYPES, projection.clone()),
        (1, "activity_gap", &["conversation_gap"][..], projection),
        (2, "activity_start", &["turn_started"][..], start),
    ] {
        assert_eq!(
            stage(at),
            &doc! {
                "from": "agent_log", "localField": "_id", "foreignField": "agent_id", "as": name,
                "let": {"head": "$last_seq", "active_turn": "$active_turn"},
                "pipeline": [
                    {"$match": {"record.kind.type": {"$in": types}, "$expr": {"$lte": ["$seq", "$$head"]}}},
                    {"$sort": {"seq": -1}}, {"$limit": 1}, {"$project": projection},
                    {"$replaceWith": {"$cond": [{"$lte": [{"$bsonSize": "$$ROOT"}, 4096]}, "$$ROOT", {"invalid": true}]}},
                ],
            }
        );
    }
}
