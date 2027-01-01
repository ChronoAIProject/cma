use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn segment_snapshot_admission_answers_once<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    expected: &'a A, current: &'a A, permits: F,
) -> bool {
    crate::rules::answers_one_result_for(permits, expected, current)
}

#[verifier::prophetic]
pub open spec fn segment_snapshot_admission_rule<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    expected: &'a A, current: &'a A, permits: F, admitted: bool,
) -> bool {
    permits.ensures((expected, current), admitted)
}

pub open spec fn segment_range_source_rule(stored: (&str, u64), expected: (&str, u64), same: bool) -> bool {
    same == (stored.0@ == expected.0@ && stored.1 == expected.1)
}

pub open spec fn segment_range_plan_rule(after: u64, through: u64, head: u64, plan: RangePlan) -> bool {
    let end = vstd::math::min(through as int, head as int);
    match plan {
        RangePlan::Conflict => end < after,
        RangePlan::Invalid => end - after > u16::MAX,
        RangePlan::Read { through, limit } => through == end && after <= end && limit == vstd::math::max(end - after, 1),
    }
}

pub open spec fn segment_selected_history_rule<H>(
    segmented: Option<&H>, head: u64, expected: u64, maximum: u64, history: SelectedHistory<'_, H>,
) -> bool {
    match history {
        SelectedHistory::Conflict => head != expected,
        SelectedHistory::Legacy => head == expected && segmented is None,
        SelectedHistory::Paged => head == expected && segmented is Some && head > maximum,
        SelectedHistory::Read(found) => head == expected && segmented == Some(found) && head <= maximum,
    }
}

#[verifier::prophetic]
pub open spec fn segment_retained_row_answers_once<F: FnOnce() -> bool>(
    selected: bool, done: F,
) -> bool {
    selected ==> crate::rules::answers_one_result(done)
}

#[verifier::prophetic]
pub open spec fn segment_retained_row_rule<F: FnOnce() -> bool>(selected: bool, done: F, retained: bool) -> bool {
    if selected { done.ensures((), !retained) } else { !retained }
}

pub open spec fn segment_page_row_rule(rows: usize, used: usize, size: usize, maximum: usize, row: PageRow) -> bool {
    let total = used + size + if rows == 0 { 0int } else { 1int };
    match row {
        PageRow::Keep(charged) => charged == total && total <= maximum,
        PageRow::Exceeded => total > maximum && rows == 0,
        PageRow::Full => total > maximum && rows != 0,
    }
}

#[verifier::prophetic]
pub open spec fn segment_preview_end_answers_once<R, F: Fn(&R) -> bool>(
    result: &Option<R>, exceeded: F,
) -> bool {
    match result {
        Some(value) => crate::rules::answers_one_result_to(exceeded, value),
        None => true,
    }
}

#[verifier::prophetic]
pub open spec fn segment_preview_end_rule<R, F: Fn(&R) -> bool>(result: Option<R>, exceeded: F, end: PreviewEnd<R>) -> bool {
    match result {
        None => end is Expired,
        Some(answer) => match end {
            PreviewEnd::Expired => false,
            PreviewEnd::Exceeded => exceeded.ensures((&answer,), true),
            PreviewEnd::Answered(kept) => kept == answer && exceeded.ensures((&answer,), false),
        },
    }
}

pub open spec fn segment_preview_rows_rule(through: u64, first: Option<u64>) -> bool {
    &&& (first is None) == (through == 0)
    &&& first matches Some(start) ==> start == vstd::math::max(through - 31, 1)
}

pub open spec fn segment_preview_message_rule(
    author: &str, agent: &str, sequence: u64, evidence: Option<MessageEvidence>, turn: Option<u64>,
) -> bool {
    match turn {
        Some(turn) => author@ == agent@ && (evidence matches Some(message) && message.role is Agent
            && message.sequence == sequence && message.turn == turn && turn < sequence),
        None => author@ == agent@ ==> !(evidence matches Some(message) && message.role is Agent
            && message.sequence == sequence && message.turn < sequence),
    }
}

pub open spec fn segment_preview_turn_rule(
    turn: u64, message: u64, recorded: u64, first_answer: Option<u64>, end: Option<u64>, holds: bool,
) -> bool {
    holds == (recorded == turn && first_answer is Some && first_answer->0 <= message
        && (end is None || message < end->0))
}

pub open spec fn segment_preview_ending(
    recorded: Ending<'_>, observed: Ending<'_>, source_completed: bool, lost_frames: u64,
) -> bool {
    match recorded {
        Ending::Completed => observed is Completed,
        Ending::Interrupted => observed is Interrupted,
        Ending::Failed { class, detail } => if source_completed {
            observed is Completed && lost_frames != 0
        } else {
            observed matches Ending::Failed { class: seen, detail: text } && seen@ == class@ && text@ == detail@
        },
    }
}

pub open spec fn segment_preview_outcome_rule(
    turn: u64, active: Option<u64>, recorded: Option<TurnEnd<'_>>, observed: Option<TurnEnd<'_>>,
    source_completed: bool, lost_frames: u64, proved: bool,
) -> bool {
    proved == match (recorded, observed) {
        (None, None) => active == Some(turn),
        (Some(expected), Some(found)) => found.turn == turn && found.at@ == expected.at@
            && segment_preview_ending(expected.ending, found.ending, source_completed, lost_frames),
        _ => false,
    }
}

pub open spec fn segment_visible_turn_rule(turn: u64, watermark: u64, visible: bool) -> bool {
    visible == (turn <= watermark)
}

pub open spec fn segment_visible_end_rule(ending: Option<u64>, watermark: u64, end: u64) -> bool {
    end == match ending {
        Some(position) => vstd::math::min(position as int, watermark as int),
        None => watermark as int,
    }
}

pub open spec fn segment_turn_rows_rule(
    rows: u64, turn: u64, owner: Option<u64>, ending: Option<u64>, watermark: u64, maximum: u64, result: TurnRows,
) -> bool {
    let end = match ending {
        Some(position) => vstd::math::min(position as int, watermark as int),
        None => watermark as int,
    };
    let sound = (owner is None || owner->0 <= watermark) && 0 < turn <= end;
    let total = rows + end - turn + 1;
    match result {
        TurnRows::Corrupt => !sound,
        TurnRows::Exceeded => sound && total > maximum,
        TurnRows::Read { end: last, rows: charged } => sound && total <= maximum && last == end && charged == total,
    }
}

pub open spec fn segment_turn_allowance_rule(used: usize, turns: usize, maximum: usize, room: Option<usize>) -> bool {
    let start = used + if turns == 0 { 0int } else { 1int };
    &&& (room is Some) == (start <= maximum)
    &&& room matches Some(left) ==> left == maximum - start
}

pub open spec fn segment_page_watermark_rule(requested: Option<u64>, head: u64, export: bool, watermark: Option<u64>) -> bool {
    let through = if requested is Some { requested->0 } else { head };
    watermark == if through == head || (through < head && !export) { Some(through) } else { None }
}

#[verifier::prophetic]
pub open spec fn segment_page_agent_answers_once<'a, A, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a A) -> u64>(
    stored: &'a A, authorized: &'a A, equal: F, last: G, export: bool,
) -> bool {
    &&& crate::rules::answers_one_result_for(equal, stored, authorized)
    &&& (!export && equal.ensures((stored, authorized), false) ==> {
        &&& crate::rules::answers_one_result_to(last, stored)
        &&& crate::rules::answers_one_result_to(last, authorized)
    })
}

#[verifier::prophetic]
pub open spec fn segment_page_agent_rule<'a, A, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a A) -> u64>(
    stored: &'a A, authorized: &'a A, equal: F, last: G, export: bool, agent: PageAgent,
) -> bool {
    match agent {
        PageAgent::Unchanged => equal.ensures((stored, authorized), true),
        PageAgent::Later => equal.ensures((stored, authorized), false) && !export
            && exists |current: u64, captured: u64| #[trigger] last.ensures((stored,), current)
                && #[trigger] last.ensures((authorized,), captured) && captured < current,
        PageAgent::Conflict => equal.ensures((stored, authorized), false) && (export
            || exists |current: u64, captured: u64| #[trigger] last.ensures((stored,), current)
                && #[trigger] last.ensures((authorized,), captured) && current <= captured),
    }
}

pub open spec fn segment_page_span_rule(
    turn: u64, owner: Option<u64>, ending: Option<u64>, watermark: u64, requested: Option<u64>, limit: u16,
    span: Option<PageSpan>,
) -> bool {
    let end = match ending {
        Some(position) => vstd::math::min(position as int, watermark as int),
        None => watermark as int,
    };
    let after = if requested is Some { requested->0 as int } else { turn - 1 };
    &&& (span is Some) == (0 < turn <= watermark && (owner is None || owner->0 <= watermark) && turn - 1 <= after < end)
    &&& span matches Some(page) ==> page.after == after && page.end == end
        && page.through == vstd::math::min(after + limit, end) && page.continued == (after != turn - 1)
}

pub open spec fn segment_page_next_rule(after: u64, admitted: u64, end: u64, next: PageNext) -> bool {
    match next {
        PageNext::Exceeded => admitted == 0,
        PageNext::Rows(through) => admitted != 0 && through == after + admitted && through < end,
        PageNext::Turn => admitted != 0 && after + admitted >= end,
    }
}

pub open spec fn segment_turn_order_rule(turn: u64, previous: Option<u64>, after: u64, follows: bool) -> bool {
    follows == (after < turn && previous == if after == 0 { None } else { Some(after) })
}

pub open spec fn segment_last_turn_rule(latest: Option<u64>, after: u64, last: bool) -> bool {
    last == (latest is None || latest->0 <= after)
}

pub open spec fn segment_usage_source_rule(segmented: bool, source: UsageSource) -> bool {
    source == if segmented { UsageSource::Captured } else { UsageSource::Legacy }
}

}
