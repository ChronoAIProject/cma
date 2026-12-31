use cma_conversation_domain::read_evidence::{
    accept_answer_turn, answer_search_step, evidence_window, full_log_failure_step,
    remaining_read_budget, valid_read_row, valid_retained_prefix, AnswerSearchStep,
    AnswerTurnRefusal, FullLogRow, FullLogStep,
};

#[test]
fn evidence_is_the_requested_dated_row() {
    assert!(valid_read_row(4, 4, true, true));
    assert!(!valid_read_row(4, 5, true, true));
    assert!(!valid_read_row(4, 4, false, true));
    assert!(!valid_read_row(4, 4, true, false));
}

#[test]
fn every_row_uses_up_its_size() {
    assert_eq!(remaining_read_budget(8, 3), Some(5));
    assert_eq!(remaining_read_budget(8, 8), Some(0));
    assert_eq!(remaining_read_budget(8, 9), None);
}

#[test]
fn a_search_ends_at_the_head_or_its_limit() {
    assert_eq!(evidence_window(4, 6, 8), (6, false));
    assert_eq!(evidence_window(4, 12, 8), (12, false));
    assert_eq!(evidence_window(4, 13, 8), (12, true));
    assert_eq!(
        evidence_window(u64::MAX - 1, u64::MAX, 8),
        (u64::MAX, false)
    );
}

#[test]
fn an_answer_lies_inside_a_bounded_turn() {
    assert_eq!(accept_answer_turn(2, 4, 6, 4), Ok(()));
    assert_eq!(
        accept_answer_turn(2, 4, 7, 4),
        Err(AnswerTurnRefusal::TooLong)
    );
    for (turn, answer, end) in [(0, 4, 6), (4, 4, 6), (5, 4, 6), (2, 6, 6), (2, 7, 6)] {
        assert_eq!(
            accept_answer_turn(turn, answer, end, 8),
            Err(AnswerTurnRefusal::NotFound)
        );
    }
}

#[test]
fn the_last_message_of_a_completed_turn_is_final() {
    for (completes, message, breaks, followed, expected) in [
        (true, false, true, false, AnswerSearchStep::Completed),
        (true, false, true, true, AnswerSearchStep::Broken),
        (false, true, false, false, AnswerSearchStep::LaterMessage),
        (false, true, false, true, AnswerSearchStep::LaterMessage),
        (false, false, true, false, AnswerSearchStep::Broken),
        (false, false, false, false, AnswerSearchStep::Continue),
        (false, false, false, true, AnswerSearchStep::Continue),
    ] {
        assert_eq!(
            answer_search_step(completes, message, breaks, followed),
            expected
        );
    }
}

#[test]
fn retained_text_belongs_to_an_open_turn() {
    assert!(valid_retained_prefix(false, false, false, 4, 6, 8));
    assert!(valid_retained_prefix(false, false, false, 6, 6, 7));
    assert!(!valid_retained_prefix(true, false, false, 4, 6, 8));
    assert!(!valid_retained_prefix(false, true, false, 4, 6, 8));
    assert!(!valid_retained_prefix(false, false, true, 4, 6, 8));
    assert!(!valid_retained_prefix(false, false, false, 7, 6, 8));
    assert!(!valid_retained_prefix(false, false, false, 4, 8, 8));
}

#[test]
fn a_full_log_fails_its_turn_and_then_its_agent() {
    let failed = FullLogRow::CapacityFailure { turn: 4 };
    let ended = FullLogRow::AgentFailed { same_time: true };
    for (failure, sequence, row, expected) in [
        (None, 7, FullLogRow::Fact, FullLogStep::Continue),
        (None, 8, failed, FullLogStep::Failed),
        (Some(8), 9, ended, FullLogStep::Settled { failure: 8 }),
        (None, 9, ended, FullLogStep::Invalid),
        (Some(8), 10, ended, FullLogStep::Invalid),
        (Some(8), 9, failed, FullLogStep::Invalid),
        (Some(8), 9, FullLogRow::Fact, FullLogStep::Invalid),
        (None, 8, FullLogRow::Other, FullLogStep::Invalid),
        (
            None,
            8,
            FullLogRow::CapacityFailure { turn: 3 },
            FullLogStep::Invalid,
        ),
        (
            Some(8),
            9,
            FullLogRow::AgentFailed { same_time: false },
            FullLogStep::Invalid,
        ),
    ] {
        assert_eq!(full_log_failure_step(failure, 4, sequence, row), expected);
    }
}
