use cma_core_store::agent_titles::title_evidence::*;

#[test]
fn exact_certified_points_follow_identity_before_eligibility() {
    let facts = IndexedTitleFacts {
        turn: 5,
        eligible: true,
        completed: true,
        owner: Some(6),
        answer: Some(TitleMessage::Agent(9)),
        end: Some(12),
    };
    assert_eq!(
        indexed_title_plan(5, facts),
        IndexedTitlePlan::Read([5, 6, 9, 12])
    );
    assert_eq!(
        indexed_title_plan(
            4,
            IndexedTitleFacts {
                eligible: false,
                ..facts
            }
        ),
        IndexedTitlePlan::Corrupt
    );
    for invalid in [
        IndexedTitleFacts {
            eligible: false,
            ..facts
        },
        IndexedTitleFacts {
            completed: false,
            ..facts
        },
        IndexedTitleFacts {
            owner: None,
            ..facts
        },
        IndexedTitleFacts {
            answer: None,
            ..facts
        },
        IndexedTitleFacts {
            answer: Some(TitleMessage::Owner),
            ..facts
        },
        IndexedTitleFacts { end: None, ..facts },
    ] {
        assert_eq!(indexed_title_plan(5, invalid), IndexedTitlePlan::Skip);
    }
}

#[test]
fn ordered_source_points_must_witness_the_certified_turn() {
    let start = TitleStart {
        turn: 5,
        origin: Some("origin"),
        model: Some("model"),
        appended_at: "time",
    };
    let exact = [
        TitleSourceRow::Started(start),
        TitleSourceRow::Owner,
        TitleSourceRow::Agent,
        TitleSourceRow::Completed(5),
    ];
    assert!(indexed_title_source(start, &exact));
    assert!(!indexed_title_source(start, &exact[..3]));
    for wrong in [
        TitleStart { turn: 4, ..start },
        TitleStart {
            origin: None,
            ..start
        },
        TitleStart {
            model: Some("other"),
            ..start
        },
        TitleStart {
            appended_at: "later",
            ..start
        },
    ] {
        assert!(!indexed_title_source(wrong, &exact));
    }
    let mut reordered = exact;
    reordered.swap(1, 2);
    assert!(!indexed_title_source(start, &reordered));
    let mut other_turn = exact;
    other_turn[3] = TitleSourceRow::Completed(6);
    assert!(!indexed_title_source(start, &other_turn));
}

#[test]
fn each_log_entry_is_read_as_its_own_row() {
    use layer2_core::ids::AgentId;
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentTranscriptRole};

    let entry = |kind| AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 5,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind,
    };
    // The numbers are those of the samples. Every other kind witnesses nothing.
    super::agent_log_events::assert_names(
        |kind| match TitleSourceRow::from(&entry(kind.clone())) {
            TitleSourceRow::Started(start) => format!("started {}", start.turn),
            TitleSourceRow::Owner => "owner".into(),
            TitleSourceRow::Agent => "agent".into(),
            TitleSourceRow::Completed(turn) => format!("completed {turn}"),
            TitleSourceRow::Other => "other".into(),
        },
        &[
            ("TurnStarted", "started 11"),
            ("OwnerMessage", "owner"),
            ("AgentMessage", "agent"),
            ("TurnCompleted", "completed 13"),
        ],
        "other",
    );
    // The entry has position 5 and starts Turn 8.
    let started = entry(AgentLogKind::TurnStarted {
        turn_sequence: 8,
        model: Some("model".into()),
        origin_key: Some("origin".into()),
    });
    let TitleSourceRow::Started(start) = TitleSourceRow::from(&started) else {
        panic!("the entry starts a turn");
    };
    assert_eq!((start.turn, start.appended_at), (8, "2026-12-31T00:00:00Z"));
    assert_eq!((start.origin, start.model), (Some("origin"), Some("model")));
    assert!(matches!(
        TitleMessage::from((9, &AgentTranscriptRole::Agent)),
        TitleMessage::Agent(9)
    ));
    assert!(matches!(
        TitleMessage::from((9, &AgentTranscriptRole::Owner)),
        TitleMessage::Owner
    ));
}
