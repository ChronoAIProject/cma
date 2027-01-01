use cma_core_store::agent_log_segments::transcript_materialize::append;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, AgentLogEntry, AgentLogKind, AgentTranscriptMessage,
        AgentTranscriptRole, AgentTranscriptTurn, AgentTurnOutcome,
    },
};

fn row(seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq,
        appended_at: "2026-09-05T00:00:09Z".into(),
        kind,
    }
}

fn transcript() -> AgentTranscriptTurn {
    AgentTranscriptTurn {
        retained_output: None,
        turn_sequence: 4,
        started_at: "2026-09-05T00:00:04Z".into(),
        origin_key: None,
        owner_message: "original owner input".into(),
        agent_messages: vec!["first".into()],
        messages: vec![AgentTranscriptMessage {
            sequence: 6,
            role: AgentTranscriptRole::Agent,
            content: "first".into(),
            appended_at: "2026-09-05T00:00:06Z".into(),
        }],
        metadata: Default::default(),
        outcome: AgentTurnOutcome::Active,
    }
}

#[test]
fn append_charges_both_arrays_and_stops_at_the_first_unaffordable_message() {
    let mut facts = super::agent_log_transcript_points::facts();
    facts.end_sequence = Some(9);
    let mut turn = transcript();
    let mut expected = transcript();
    expected.agent_messages.push("quote: \"".into());
    expected.messages.push(AgentTranscriptMessage {
        sequence: 8,
        role: AgentTranscriptRole::Agent,
        content: "quote: \"".into(),
        appended_at: "2026-09-05T00:00:09Z".into(),
    });
    let budget = serde_json::to_vec(&expected).unwrap().len();
    let evidence = || {
        vec![
            row(7, AgentLogKind::Deleted),
            row(
                8,
                AgentLogKind::AgentMessage {
                    content: "quote: \"".into(),
                },
            ),
            row(
                9,
                AgentLogKind::OwnerMessage {
                    content: "next".into(),
                },
            ),
            row(10, AgentLogKind::Deleted),
        ]
    };
    assert_eq!(append(&facts, &mut turn, evidence(), budget).unwrap(), 2);
    assert_eq!(turn, expected);

    let mut short = transcript();
    assert_eq!(
        append(&facts, &mut short, evidence(), budget - 1).unwrap(),
        1
    );
    assert_eq!(short, transcript());
    assert!(matches!(
        append(
            &facts,
            &mut short,
            vec![row(10, AgentLogKind::Deleted)],
            budget
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));
    let too_small = serde_json::to_vec(&short).unwrap().len() - 1;
    assert_eq!(
        append(&facts, &mut short, Vec::new(), too_small),
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
}
