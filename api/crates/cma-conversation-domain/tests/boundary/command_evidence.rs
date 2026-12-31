use cma_conversation_domain::command_evidence::{
    closes_approvals, evidence_prefix, matches_certified_end, matches_command_rows,
    next_evidence_row, settles_captured_head, valid_certified_row, valid_pending_approval,
    valid_prewrite_end, CertifiedOutcome, CommandRows, IndexedTurn, PrefixRefusal,
};
use cma_conversation_domain::turn_points::TurnEndPoint;

const FACTS: IndexedTurn = IndexedTurn {
    turn: 7,
    end: Some(12),
    prewrite: Some(11),
    approval: Some(9),
};
const MESSAGE: CommandRows = CommandRows {
    message: true,
    start: 7,
    fence: 6,
    delivery: 11,
    terminal: Some(12),
    prewrite: Some(11),
    approval: Some(9),
};
const CONTROL: CommandRows = CommandRows {
    message: false,
    fence: 10,
    prewrite: None,
    ..MESSAGE
};

#[test]
fn evidence_reads_every_row_of_one_agent() {
    assert!(next_evidence_row(false, true, true, 0, 1));
    for sequence in [0, 4, 6] {
        assert!(!next_evidence_row(false, true, true, 4, sequence));
    }
    assert!(!next_evidence_row(true, true, true, 4, 5));
    assert!(!next_evidence_row(false, false, true, 4, 5));
    assert!(!next_evidence_row(false, true, false, 4, 5));
    assert!(!next_evidence_row(false, true, true, u64::MAX, u64::MAX));
}

#[test]
fn only_an_ordinary_message_starts_at_its_dispatch() {
    assert_eq!(evidence_prefix(true, 6, 7), Ok(5));
    assert_eq!(
        evidence_prefix(true, 0, 1),
        Err(PrefixRefusal::NoEarlierRow)
    );
    for (ordinary, operation, turn) in [
        (false, 6, 7),
        (true, 6, 6),
        (true, 6, 8),
        (true, 7, 6),
        (true, u64::MAX, u64::MAX),
    ] {
        assert_eq!(
            evidence_prefix(ordinary, operation, turn),
            Err(PrefixRefusal::NotAnOrdinaryMessage)
        );
    }
}

#[test]
fn command_rows_repeat_the_turn_index() {
    assert!(matches_command_rows(MESSAGE, 6, FACTS));
    assert!(matches_command_rows(CONTROL, 10, FACTS));
    for changed in [
        CommandRows {
            start: 8,
            ..MESSAGE
        },
        CommandRows {
            fence: 5,
            ..MESSAGE
        },
        CommandRows {
            delivery: 5,
            ..MESSAGE
        },
        CommandRows {
            terminal: None,
            ..MESSAGE
        },
        CommandRows {
            prewrite: None,
            ..MESSAGE
        },
        CommandRows {
            approval: None,
            ..MESSAGE
        },
    ] {
        assert!(!matches_command_rows(changed, 6, FACTS));
    }
    let named = CommandRows {
        prewrite: Some(11),
        ..CONTROL
    };
    assert!(!matches_command_rows(named, 10, FACTS));
    for (fence, open, expected) in [
        (7, false, false),
        (8, false, true),
        (11, false, true),
        (12, false, false),
        (12, true, true),
    ] {
        let end = if open { None } else { FACTS.end };
        let rows = CommandRows {
            fence,
            delivery: 12,
            terminal: end,
            ..CONTROL
        };
        let facts = IndexedTurn { end, ..FACTS };
        assert_eq!(matches_command_rows(rows, fence, facts), expected);
    }
}

#[test]
fn a_lifecycle_end_closes_only_settled_approvals() {
    let rows = CommandRows {
        delivery: 8,
        terminal: None,
        prewrite: None,
        ..MESSAGE
    };
    assert!(closes_approvals(true, false, rows, 10));
    assert!(!closes_approvals(true, false, rows, 9));
    assert!(!closes_approvals(true, true, rows, 10));
    assert!(!closes_approvals(false, false, rows, 10));
    for changed in [
        CommandRows {
            message: false,
            ..rows
        },
        CommandRows {
            terminal: Some(9),
            ..rows
        },
        CommandRows {
            delivery: 10,
            ..rows
        },
    ] {
        assert!(!closes_approvals(true, false, changed, 10));
    }
    let quiet = CommandRows {
        delivery: 6,
        approval: None,
        ..rows
    };
    assert!(!closes_approvals(true, false, quiet, 7));
    assert!(closes_approvals(true, false, quiet, 8));
}

#[test]
fn a_pending_approval_belongs_to_the_open_turn() {
    let facts = IndexedTurn { end: None, ..FACTS };
    for (sequence, expected) in [(7, false), (8, true), (9, true), (10, false)] {
        assert_eq!(valid_pending_approval(facts, true, sequence), expected);
        assert!(!valid_pending_approval(facts, false, sequence));
        assert!(!valid_pending_approval(FACTS, true, sequence));
    }
    let unchanged = IndexedTurn {
        approval: None,
        ..facts
    };
    assert!(!valid_pending_approval(unchanged, true, 8));
}

#[test]
fn a_prewrite_failure_ends_its_turn() {
    assert!(valid_prewrite_end(11, Some(12), true, true));
    assert!(!valid_prewrite_end(11, Some(12), false, true));
    assert!(!valid_prewrite_end(11, Some(12), true, false));
    for end in [None, Some(10), Some(11), Some(13)] {
        assert!(!valid_prewrite_end(11, end, true, true));
    }
}

#[test]
fn certified_rows_stay_inside_the_captured_log() {
    for (sequence, expected) in [(0, false), (1, true), (9, true), (10, false)] {
        assert_eq!(valid_certified_row(sequence, 9, true, true), expected);
        assert!(!valid_certified_row(sequence, 9, false, true));
        assert!(!valid_certified_row(sequence, 9, true, false));
    }
}

#[test]
fn a_certified_end_repeats_the_original_terminal() {
    use CertifiedOutcome::{Active, Completed, Failed, Interrupted};
    let done = TurnEndPoint::Completed { turn: 7 };
    let failure = TurnEndPoint::Failed {
        turn: 7,
        certified: true,
    };
    let stopped = TurnEndPoint::Interrupted {
        turn: 7,
        certified: true,
    };
    for (row, outcome, sourced, lost) in [
        (done, Completed, true, 0),
        (done, Completed, true, 1),
        (done, Failed, true, 1),
        (failure, Failed, false, 0),
        (failure, Failed, false, 1),
        (stopped, Interrupted, false, 0),
        (stopped, Interrupted, true, 0),
    ] {
        assert!(matches_certified_end(
            7,
            Some(row),
            outcome,
            sourced,
            lost,
            true
        ));
        assert!(!matches_certified_end(
            8,
            Some(row),
            outcome,
            sourced,
            lost,
            true
        ));
        assert!(!matches_certified_end(
            7,
            Some(row),
            outcome,
            sourced,
            lost,
            false
        ));
        assert!(!matches_certified_end(
            7, None, outcome, sourced, lost, true
        ));
    }
    assert!(matches_certified_end(7, None, Active, false, 0, false));
    let changed = TurnEndPoint::Failed {
        turn: 7,
        certified: false,
    };
    for (row, outcome, sourced, lost) in [
        (done, Active, true, 0),
        (done, Completed, false, 0),
        (done, Failed, true, 0),
        (done, Failed, false, 1),
        (done, Interrupted, true, 0),
        (failure, Failed, true, 1),
        (failure, Completed, true, 0),
        (changed, Failed, false, 0),
        (stopped, Failed, false, 0),
        (TurnEndPoint::Other, Completed, true, 0),
    ] {
        assert!(!matches_certified_end(
            7,
            Some(row),
            outcome,
            sourced,
            lost,
            true
        ));
    }
}

#[test]
fn evidence_settles_only_at_the_captured_head() {
    for (observed, expected) in [
        (None, true),
        (Some(8), true),
        (Some(9), true),
        (Some(10), false),
    ] {
        assert_eq!(settles_captured_head(true, true, 9, 9, observed), expected);
        assert!(!settles_captured_head(false, true, 9, 9, observed));
        assert!(!settles_captured_head(true, false, 9, 9, observed));
        assert!(!settles_captured_head(true, true, 8, 9, observed));
        assert!(!settles_captured_head(true, true, 10, 9, observed));
    }
}
