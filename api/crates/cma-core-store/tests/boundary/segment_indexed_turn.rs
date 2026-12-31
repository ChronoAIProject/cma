use cma_core_store::segment_indexed_turn::{
    load_turn,
    rules::{
        output_metadata, source_matches, turn_in_snapshot, turn_index_matches,
        validate_turn_evidence, FollowingPoint, TurnStart,
    },
    TurnRead,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_output_index::{AgentOutputTotals, AgentTurnOutputIndex},
        store::SandboxStoreError,
        AgentLogEntry, AgentLogKind, AgentLogTurnFacts, AgentTranscriptRole, AgentTurnOutcome,
    },
};

#[test]
fn admission_refuses_zero_and_beyond_snapshot() {
    assert!(!turn_in_snapshot(0, 8));
    assert!(!turn_in_snapshot(9, 8));
    assert!(turn_in_snapshot(8, 8));
}

#[test]
fn invalid_index_prevents_facts_validation() {
    use std::cell::Cell;

    let index = 7_u64;
    let facts = 5_u64;
    let refused = validate_turn_evidence(
        &index,
        &facts,
        |_| Err("index refusal"),
        |_, _| -> Result<(), &str> { panic!("facts must not be checked after index refusal") },
    );
    assert_eq!(refused, Err("index refusal"));
    let checked = Cell::new(false);
    let result = validate_turn_evidence(
        &index,
        &facts,
        |value| {
            assert!(std::ptr::eq(value, &index));
            checked.set(true);
            Ok(())
        },
        |limit, value| {
            assert!(checked.get());
            assert!(std::ptr::eq(limit, &index));
            assert!(std::ptr::eq(value, &facts));
            Err("facts refusal")
        },
    );
    assert_eq!(result, Err("facts refusal"));
}

#[test]
fn retained_index_must_match_identity_and_both_turns() {
    assert!(turn_index_matches("agt", "agt", 5, 5, 5, 8, 9, Some(8)));
    assert!(!turn_index_matches("agt", "foreign", 5, 5, 5, 8, 9, None));
    assert!(!turn_index_matches("agt", "agt", 5, 4, 5, 8, 9, None));
    assert!(!turn_index_matches("agt", "agt", 5, 5, 4, 8, 9, None));
    assert!(!turn_index_matches("agt", "agt", 5, 5, 5, 10, 9, None));
    assert!(!turn_index_matches("agt", "agt", 5, 5, 5, 8, 9, Some(9)));
}

#[test]
fn following_turn_must_match_its_own_source_row() {
    let start = TurnStart {
        turn: 5,
        origin_key: Some("origin"),
        model: Some("model"),
        appended_at: "first",
    };
    assert!(!source_matches(start, None, FollowingPoint::Absent));
    assert!(!source_matches(start, Some(start), FollowingPoint::Other));
    assert!(!source_matches(
        start,
        Some(start),
        FollowingPoint::Turn { row: 9, turn: 8 }
    ));
    assert!(source_matches(
        start,
        Some(start),
        FollowingPoint::Turn { row: 9, turn: 9 }
    ));
    for drift in [
        TurnStart { turn: 4, ..start },
        TurnStart {
            origin_key: None,
            ..start
        },
        TurnStart {
            model: Some("other"),
            ..start
        },
        TurnStart {
            appended_at: "later",
            ..start
        },
    ] {
        assert!(!source_matches(start, Some(drift), FollowingPoint::Absent));
    }
}

#[test]
fn metadata_preserves_each_fact_and_refuses_unlocated_usage() {
    let fields = output_metadata(true, false, Some(9), Some(11), Some(7)).unwrap();
    assert!(!fields.legacy_model_known);
    assert_eq!(fields.usage_sequence, Some(9));
    assert_eq!(fields.terminal_sequence, Some(11));
    assert_eq!(fields.prewrite_sequence, Some(7));
    assert!(output_metadata(true, true, None, Some(11), Some(7)).is_none());
    assert!(output_metadata(false, true, Some(9), Some(11), Some(7)).is_none());
}

pub(super) const AT: &str = "2026-01-01T00:00:00Z";

pub(super) fn facts() -> AgentLogTurnFacts {
    AgentLogTurnFacts {
        turn_sequence: 5,
        previous_turn: None,
        started_at: AT.into(),
        origin_key: None,
        model: Some("fixture-model".into()),
        legacy_model_known: false,
        response_usage: None,
        response_usage_sequence: None,
        prewrite_failure_sequence: None,
        approval_change_sequence: None,
        conversation_id: "conversation".into(),
        runtime_generation: 1,
        usage: None,
        usage_sequence: None,
        owner_sequence: Some(4),
        first_assistant_sequence: None,
        last_message: Some((4, AgentTranscriptRole::Owner, true)),
        metadata_sequence: None,
        lost_frames: 0,
        first_gap_sequence: None,
        end_sequence: None,
        source_completed: false,
        title_eligible: false,
        outcome: AgentTurnOutcome::Active,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Observation {
    Facts(u64),
    Index(u64),
    Source(Vec<u64>),
}

#[derive(Default)]
struct Recording {
    events: Vec<Observation>,
    refuse_index: bool,
}

impl TurnRead for Recording {
    async fn read_facts(&mut self, turn: u64) -> Result<Box<AgentLogTurnFacts>, SandboxStoreError> {
        self.events.push(Observation::Facts(turn));
        Ok(Box::new(facts()))
    }

    async fn read_index(&mut self, turn: u64) -> Result<AgentTurnOutputIndex, SandboxStoreError> {
        self.events.push(Observation::Index(turn));
        if self.refuse_index {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(AgentTurnOutputIndex {
            agent_id: AgentId("agt_fixture".into()),
            turn_sequence: 5,
            through_sequence: 7,
            changes: 0,
            totals: AgentOutputTotals::default(),
        })
    }

    async fn read_source(
        &mut self,
        points: &[u64],
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.events.push(Observation::Source(points.to_vec()));
        Ok(points
            .iter()
            .copied()
            .map(|seq| AgentLogEntry {
                agent_id: AgentId("agt_fixture".into()),
                seq,
                appended_at: AT.into(),
                kind: AgentLogKind::TurnStarted {
                    turn_sequence: seq,
                    origin_key: None,
                    model: Some("fixture-model".into()),
                },
            })
            .collect())
    }
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("bad evidence".into())
}

#[tokio::test]
async fn certified_evidence_precedes_bounded_source_points() {
    let agent = AgentId("agt_fixture".into());
    let mut port = Recording::default();
    assert!(matches!(
        load_turn(&mut port, &agent, 9, 0, corrupt).await,
        Err(SandboxStoreError::NotFound)
    ));
    assert!(port.events.is_empty());
    let mut refused = Recording {
        refuse_index: true,
        ..Recording::default()
    };
    assert!(matches!(
        load_turn(&mut refused, &agent, 9, 5, corrupt).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        refused.events,
        [Observation::Facts(5), Observation::Index(5)]
    );
    let (turn, index) = load_turn(&mut port, &agent, 9, 5, corrupt).await.unwrap();
    assert_eq!(turn.facts.turn_sequence, 5);
    assert_eq!(index.through_sequence, 7);
    assert_eq!(
        port.events,
        [
            Observation::Facts(5),
            Observation::Index(5),
            Observation::Source(vec![5, 8])
        ]
    );
}

#[test]
fn a_missing_turn_record_has_only_the_callers_refusal() {
    use cma_core_store::segment_indexed_turn::rules::required_turn_record;

    let mut refusals = 0;
    let mut refuse = || {
        refusals += 1;
        "corrupt"
    };
    assert_eq!(required_turn_record(Some(7), &mut refuse), Ok(7));
    assert_eq!(
        required_turn_record(None::<u64>, &mut refuse),
        Err("corrupt")
    );
    assert_eq!(refusals, 1);
}
