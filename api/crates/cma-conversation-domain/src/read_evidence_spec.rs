verus! {

pub open spec fn read_row_rule(requested: u64, sequence: u64, same_agent: bool, dated: bool, valid: bool) -> bool {
    valid <==> requested == sequence && same_agent && dated
}

pub open spec fn read_budget_rule(budget: usize, size: usize, rest: Option<usize>) -> bool {
    match rest {
        Some(left) => left + size == budget,
        None => size > budget,
    }
}

pub open spec fn evidence_window_rule(after: u64, head: u64, rows: u64, window: (u64, bool)) -> bool {
    let last = vstd::math::min(after + rows, u64::MAX as int);
    window.0 == vstd::math::min(head as int, last) && (window.1 <==> head > last)
}

pub open spec fn answer_turn_rule(
    turn: u64, answer: u64, end: u64, most: u64, accepted: Result<(), AnswerTurnRefusal>,
) -> bool {
    let inside = 0 < turn < answer < end;
    match accepted {
        Ok(_) => inside && end <= turn + most,
        Err(AnswerTurnRefusal::TooLong) => inside && end > turn + most,
        Err(AnswerTurnRefusal::NotFound) => !inside,
    }
}

pub open spec fn answer_search_rule(
    completes: bool, message: bool, breaks: bool, followed: bool, step: AnswerSearchStep,
) -> bool {
    let found = completes && !followed;
    match step {
        AnswerSearchStep::Completed => found,
        AnswerSearchStep::LaterMessage => !found && message,
        AnswerSearchStep::Broken => !found && !message && breaks,
        AnswerSearchStep::Continue => !found && !message && !breaks,
    }
}

pub open spec fn retained_prefix_rule(
    empty: bool, closed: bool, foreign: bool, turn: u64, after: u64, head: u64, valid: bool,
) -> bool {
    valid <==> turn <= after < head && !(empty || closed || foreign)
}

pub open spec fn full_log_failure_rule(
    failure: Option<u64>, turn: u64, sequence: u64, row: FullLogRow, step: FullLogStep,
) -> bool {
    let failed = failure is None && row == (FullLogRow::CapacityFailure { turn });
    let settled = failure is Some && failure->Some_0 + 1 == sequence && row == (FullLogRow::AgentFailed { same_time: true });
    let fact = failure is None && row is Fact;
    match step {
        FullLogStep::Continue => fact,
        FullLogStep::Failed => failed,
        FullLogStep::Settled { failure: row } => settled && failure == Some(row),
        FullLogStep::Invalid => !fact && !failed && !settled,
    }
}

}
