use super::{
    agent_log_event_views::every_record, agent_log_events::assert_names,
    agent_log_transcript_points::facts,
};
use cma_core_store::agent_log_segments::{
    capture_legacy::reply_text,
    event_views::{completed_turn, owner_text, turn_start},
    evidence::EvidenceRecord,
    ordinary::{rules::*, stored_approval, title_facts, turn_facts},
    transcript_materialize::header::Start,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{AgentLogEntry, AgentLogKind, AgentTranscriptRole},
};

fn row(kind: &AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq: 9,
        appended_at: "at".into(),
        kind: kind.clone(),
    }
}

#[test]
fn a_point_is_one_position_of_the_log() {
    assert_eq!(point_range(1, 9), Some((0, 1)));
    assert_eq!(point_range(9, 9), Some((8, 9)));
    assert_eq!((point_range(0, 9), point_range(10, 9)), (None, None));
    assert_eq!(point_range(0, 0), None);
}

#[test]
fn an_answer_is_proved_by_its_own_rows() {
    // The table gives turn 11 its start and turn 13 its completion.
    assert_names(
        |kind| {
            let start = turn_start(&row(kind)).map(|start| start.sequence);
            answer_proved(11, start, Some(b"text"), Some(11)).to_string()
        },
        &[("TurnStarted", "true")],
        "false",
    );
    assert_names(
        |kind| {
            let text = reply_text(kind).map(|text| text.trim().as_bytes());
            answer_proved(11, Some(11), text, Some(11)).to_string()
        },
        &[("AgentMessage", "true")],
        "false",
    );
    assert_names(
        |kind| {
            let end = completed_turn(&row(kind)).map(|(turn, _)| turn);
            answer_proved(13, Some(13), Some(b"text"), end).to_string()
        },
        &[("TurnCompleted", "true")],
        "false",
    );
    let blank = " \n\u{a0}".trim().as_bytes();
    assert!(!answer_proved(11, Some(11), Some(blank), Some(11)));
    assert!(!answer_proved(11, Some(12), Some(b"text"), Some(11)));
    assert!(!answer_proved(11, Some(11), Some(b"text"), Some(12)));
}

#[test]
fn only_a_turn_and_an_approval_record_are_read() {
    for record in every_record() {
        let name = format!("{record:?}");
        let approval = match &record {
            EvidenceRecord::Approval { .. } => Some(("approval", 1, Some(9), Some(4))),
            _ => None,
        };
        let turn = match &record {
            EvidenceRecord::Turn { facts } => Some(facts.clone()),
            _ => None,
        };
        let record = Some(record);
        let read = stored_approval(&record)
            .map(|stored| (stored.id, stored.epoch, stored.request, stored.turn));
        assert_eq!(read, approval, "{name}");
        assert_eq!(turn_facts(record), turn, "{name}");
    }
    assert!(stored_approval(&None).is_none() && turn_facts(None).is_none());
}

#[test]
fn only_a_current_approval_is_read() {
    let stored = |epoch, request, turn| StoredApproval {
        id: "own",
        epoch,
        request,
        turn,
    };
    let point = |stored: StoredApproval<'_>| approval_point(&stored, "own", 3, Some(4));
    assert_eq!(point(stored(3, Some(7), Some(4))), ApprovalPoint::Read(7));
    assert_eq!(point(stored(2, Some(7), Some(4))), ApprovalPoint::Absent);
    assert_eq!(point(stored(2, Some(7), Some(5))), ApprovalPoint::Absent);
    assert_eq!(point(stored(3, None, Some(5))), ApprovalPoint::Absent);
    assert_eq!(point(stored(4, Some(7), Some(4))), ApprovalPoint::Corrupt);
    assert_eq!(point(stored(3, Some(7), Some(5))), ApprovalPoint::Corrupt);
    assert_eq!(point(stored(3, Some(7), None)), ApprovalPoint::Corrupt);
    let own = stored(3, Some(7), None);
    assert_eq!(approval_point(&own, "own", 3, None), ApprovalPoint::Read(7));
    assert_eq!(
        approval_point(&own, "other", 3, None),
        ApprovalPoint::Corrupt
    );
}

#[test]
fn a_title_needs_a_completed_turn() {
    let mut turn = facts();
    turn.turn_sequence = 4;
    (turn.title_eligible, turn.source_completed) = (true, true);
    (turn.owner_sequence, turn.end_sequence) = (Some(5), Some(7));
    turn.last_message = Some((6, AgentTranscriptRole::Agent, false));
    let points = |facts: &_| title_points(4, &title_facts(facts));
    assert_eq!(points(&turn), TitlePoints::Read([4, 5, 6, 7]));
    assert_eq!(title_points(3, &title_facts(&turn)), TitlePoints::Corrupt);
    let changed = |change: fn(&mut layer2_core::sandbox::AgentLogTurnFacts)| {
        let mut turn = turn.clone();
        change(&mut turn);
        points(&turn)
    };
    for absent in [
        changed(|turn| turn.title_eligible = false),
        changed(|turn| turn.source_completed = false),
        changed(|turn| turn.owner_sequence = None),
        changed(|turn| turn.end_sequence = None),
        changed(|turn| turn.last_message = None),
        changed(|turn| turn.last_message = Some((6, AgentTranscriptRole::Owner, true))),
    ] {
        assert_eq!(absent, TitlePoints::Absent);
    }
}

#[test]
fn a_title_is_proved_by_its_own_rows() {
    fn start<'a>(sequence: u64, at: &'a str, model: Option<&'a str>) -> Start<'a> {
        Start {
            sequence,
            at,
            origin: None,
            model,
        }
    }
    let texts = (Some("owner"), Some("agent"));
    let own = || start(11, "at", None);
    assert!(title_proved(own(), Some(own()), texts, Some(11)));
    for other in [
        start(12, "at", None),
        start(11, "later", None),
        start(11, "at", Some("model")),
    ] {
        assert!(!title_proved(own(), Some(other), texts, Some(11)));
    }
    assert!(!title_proved(own(), None, texts, Some(11)));
    assert!(!title_proved(own(), Some(own()), texts, Some(12)));
    assert_names(
        |kind| {
            title_proved(
                own(),
                Some(own()),
                (owner_text(kind), Some("agent")),
                Some(11),
            )
            .to_string()
        },
        &[("OwnerMessage", "true")],
        "false",
    );
    assert_names(
        |kind| {
            title_proved(
                own(),
                Some(own()),
                (Some("owner"), reply_text(kind)),
                Some(11),
            )
            .to_string()
        },
        &[("AgentMessage", "true")],
        "false",
    );
}
