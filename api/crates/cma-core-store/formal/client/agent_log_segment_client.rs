use cma_core_store::agent_log_segment_reads::rules::segment_snapshot_admission_rule;
use cma_core_store::agent_log_segment_reads::rules::segment_snapshot_admission_answers_once;
use cma_core_store::agent_log_segment_reads::rules::segment_retained_row_rule;
use cma_core_store::agent_log_segment_reads::rules::segment_retained_row_answers_once;
use cma_core_store::agent_log_segment_reads::rules::segment_preview_end_rule;
use cma_core_store::agent_log_segment_reads::rules::segment_preview_end_answers_once;
use cma_core_store::agent_log_segment_reads::rules::segment_page_agent_rule;
use cma_core_store::agent_log_segment_reads::rules::segment_page_agent_answers_once;
use cma_core_store::agent_log_segment_reads::rules::PreviewEnd;
use cma_core_store::agent_log_segment_reads::rules::PageAgent;
use cma_core_store::agent_log_segment_reads::rules::*;
use cma_core_store::agent_log_segments::{
    answer::rules::{MessageEvidence, MessageRole},
    transcript_materialize::header::Ending,
};
use vstd::prelude::*;

verus! {

struct Captured {
    id: u64,
    last: u64,
}

fn same(left: &Captured, right: &Captured) -> (equal: bool)
    ensures equal == (left.id == right.id && left.last == right.last),
{
    left.id == right.id && left.last == right.last
}

fn last(value: &Captured) -> (position: u64)
    ensures position == value.last,
{
    value.last
}

pub fn a_snapshot_keeps_the_callers_relation() {
    let expected = Captured { id: 1, last: 4 };
    let other = Captured { id: 2, last: 4 };
    let admitted = admits_snapshot(&expected, &expected, same);
    let refused = admits_snapshot(&expected, &other, same);
    assert(admitted && !refused); // checks segment_snapshot_admission_rule with agent_log_segment_client::a_snapshot_keeps_the_callers_relation in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_range_reads_one_agent_at_one_position(agent: &str, other: &str)
    requires agent@ != other@,
{
    let bound = same_range_source((agent, 9), (agent, 9));
    let foreign = same_range_source((other, 9), (agent, 9));
    let later = same_range_source((agent, 10), (agent, 9));
    assert(bound && !foreign && !later); // checks segment_range_source_rule with agent_log_segment_client::a_range_reads_one_agent_at_one_position in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_range_ends_at_the_captured_head() {
    let cut = range_plan(4, 90, 9);
    let empty = range_plan(9, 90, 9);
    let beyond = range_plan(10, 90, 9);
    let wide = range_plan(0, 70000, 80000);
    assert(cut == (RangePlan::Read { through: 9, limit: 5 }) && empty == (RangePlan::Read { through: 9, limit: 1 }) && beyond is Conflict && wide is Invalid); // checks segment_range_plan_rule with agent_log_segment_client::a_range_ends_at_the_captured_head in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_selection_needs_a_short_segmented_log(head: u64) {
    let read = selected_history(Some(&head), 200, 200, 200);
    let paged = selected_history(Some(&head), 201, 201, 200);
    let legacy = selected_history(None::<&u64>, 201, 201, 200);
    let changed = selected_history(None::<&u64>, 200, 199, 200);
    assert(read == SelectedHistory::Read(&head) && paged is Paged && legacy is Legacy && changed is Conflict); // checks segment_selected_history_rule with agent_log_segment_client::a_selection_needs_a_short_segmented_log in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

fn complete() -> (done: bool)
    ensures done,
{
    true
}

fn incomplete() -> (done: bool)
    ensures !done,
{
    false
}

pub fn a_complete_selection_keeps_no_more_rows() {
    let kept = retains_row(true, incomplete);
    let finished = retains_row(true, complete);
    let skipped = retains_row(false, incomplete);
    assert(kept && !finished && !skipped); // checks segment_retained_row_rule with agent_log_segment_client::a_complete_selection_keeps_no_more_rows in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_page_stops_before_the_row_that_does_not_fit() {
    let first = page_row(0, 2, 98, 100);
    let single = page_row(0, 2, 99, 100);
    let next = page_row(1, 50, 49, 100);
    let full = page_row(1, 50, 50, 100);
    assert(first == PageRow::Keep(100) && single is Exceeded && next == PageRow::Keep(100) && full is Full); // checks segment_page_row_rule with agent_log_segment_client::a_page_stops_before_the_row_that_does_not_fit in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

fn over(result: &u64) -> (exceeded: bool)
    ensures exceeded == (*result > 9),
{
    *result > 9
}

pub fn a_preview_ends_with_its_own_reason() {
    let expired = preview_end(None, over);
    let full = preview_end(Some(10), over);
    let answered = preview_end(Some(9), over);
    assert(expired is Expired && full is Exceeded && answered == PreviewEnd::Answered(9u64)); // checks segment_preview_end_rule with agent_log_segment_client::a_preview_ends_with_its_own_reason in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_preview_searches_the_newest_rows() {
    let none = preview_rows(0);
    let short = preview_rows(5);
    let exact = preview_rows(32);
    let long = preview_rows(100);
    assert(none is None && short == Some(1u64) && exact == Some(1u64) && long == Some(69u64)); // checks segment_preview_rows_rule with agent_log_segment_client::a_preview_searches_the_newest_rows in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_preview_message_lies_in_its_turn() {
    let open = preview_turn(4, 9, 4, Some(6), None);
    let ended = preview_turn(4, 9, 4, Some(9), Some(10));
    let late = preview_turn(4, 9, 4, Some(6), Some(9));
    let early = preview_turn(4, 9, 4, Some(10), None);
    let silent = preview_turn(4, 9, 4, None, None);
    let foreign = preview_turn(4, 9, 3, Some(6), None);
    assert(open && ended && !late && !early && !silent && !foreign); // checks segment_preview_turn_rule with agent_log_segment_client::a_preview_message_lies_in_its_turn in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_preview_turn_has_its_exact_end(at: &str, later: &str, class: &str, detail: &str)
    requires at@ != later@, class@ != detail@,
{
    let active = preview_outcome(4, Some(4), None, None, false, 0);
    let other = preview_outcome(4, Some(3), None, None, false, 0);
    let completed = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Completed }),
        Some(TurnEnd { turn: 4, at, ending: Ending::Completed }), true, 0);
    let moved = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Completed }),
        Some(TurnEnd { turn: 4, at: later, ending: Ending::Completed }), true, 0);
    let lost = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class, detail } }),
        Some(TurnEnd { turn: 4, at, ending: Ending::Completed }), true, 2);
    let hidden = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class, detail } }),
        Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class, detail } }), true, 2);
    let failed = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class, detail } }),
        Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class, detail } }), false, 0);
    let changed = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class, detail } }),
        Some(TurnEnd { turn: 4, at, ending: Ending::Failed { class: detail, detail } }), false, 0);
    let missing = preview_outcome(4, None, Some(TurnEnd { turn: 4, at, ending: Ending::Interrupted }), None, false, 0);
    assert(active && !other && completed && !moved && lost && !hidden && failed && !changed && !missing); // checks segment_preview_outcome_rule with agent_log_segment_client::a_preview_turn_has_its_exact_end in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_later_turn_is_not_visible() {
    let last_visible = visible_turn(9, 9);
    let later = visible_turn(10, 9);
    assert(last_visible && !later); // checks segment_visible_turn_rule with agent_log_segment_client::a_later_turn_is_not_visible in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_turn_ends_inside_the_prefix() {
    let ended = visible_end(Some(6), 9);
    let later = visible_end(Some(12), 9);
    let open = visible_end(None, 9);
    assert(ended == 6 && later == 9 && open == 9); // checks segment_visible_end_rule with agent_log_segment_client::a_turn_ends_inside_the_prefix in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_transcript_reads_whole_turns_within_its_rows() {
    let first = turn_rows(0, 3, Some(4), Some(9), 20, 200);
    let limit = turn_rows(193, 3, Some(4), Some(9), 20, 200);
    let over = turn_rows(194, 3, Some(4), Some(9), 20, 200);
    let owner = turn_rows(0, 3, Some(21), Some(9), 20, 200);
    let backwards = turn_rows(0, 3, None, Some(2), 20, 200);
    assert(first == (TurnRows::Read { end: 9, rows: 7 }) && limit == (TurnRows::Read { end: 9, rows: 200 }) && over is Exceeded && owner is Corrupt && backwards is Corrupt); // checks segment_turn_rows_rule with agent_log_segment_client::a_transcript_reads_whole_turns_within_its_rows in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_turn_has_the_remaining_bytes() {
    let first = turn_allowance(40, 0, 100);
    let next = turn_allowance(40, 1, 100);
    let full = turn_allowance(100, 1, 100);
    assert(first == Some(60usize) && next == Some(59usize) && full is None); // checks segment_turn_allowance_rule with agent_log_segment_client::a_turn_has_the_remaining_bytes in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn an_export_covers_the_complete_log() {
    let whole = page_watermark(None, 9, true);
    let exact = page_watermark(Some(9), 9, true);
    let partial = page_watermark(Some(8), 9, true);
    let prefix = page_watermark(Some(8), 9, false);
    let beyond = page_watermark(Some(10), 9, false);
    assert(whole == Some(9u64) && exact == Some(9u64) && partial is None && prefix == Some(8u64) && beyond is None); // checks segment_page_watermark_rule with agent_log_segment_client::an_export_covers_the_complete_log in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn only_a_later_log_may_differ() {
    let authorized = Captured { id: 1, last: 4 };
    let later = Captured { id: 1, last: 5 };
    let changed = Captured { id: 2, last: 4 };
    let same_agent = page_agent(&authorized, &authorized, same, last, true);
    let appended = page_agent(&later, &authorized, same, last, false);
    let export = page_agent(&later, &authorized, same, last, true);
    let replaced = page_agent(&changed, &authorized, same, last, false);
    assert(same_agent is Unchanged && appended is Later && export is Conflict && replaced is Conflict); // checks segment_page_agent_rule with agent_log_segment_client::only_a_later_log_may_differ in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_page_starts_inside_its_turn() {
    let first = page_span(3, Some(2), Some(9), 20, None, 4);
    let last_rows = page_span(3, Some(2), Some(9), 20, Some(7), 4);
    let before = page_span(3, Some(2), Some(9), 20, Some(1), 4);
    let finished = page_span(3, Some(2), Some(9), 20, Some(9), 4);
    let later = page_span(21, Some(2), None, 20, None, 4);
    let owner = page_span(3, Some(21), Some(9), 20, None, 4);
    assert(first == Some(PageSpan { after: 2, end: 9, through: 6, continued: false }) && last_rows == Some(PageSpan { after: 7, end: 9, through: 9, continued: true }) && before is None && finished is None && later is None && owner is None); // checks segment_page_span_rule with agent_log_segment_client::a_page_starts_inside_its_turn in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_page_continues_after_its_last_row() {
    let rows = page_next(2, 4, 9);
    let turn = page_next(5, 4, 9);
    let none = page_next(2, 0, 9);
    assert(rows == PageNext::Rows(6) && turn is Turn && none is Exceeded); // checks segment_page_next_rule with agent_log_segment_client::a_page_continues_after_its_last_row in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn turns_name_the_one_before() {
    let first = turn_follows(3, None, 0);
    let next = turn_follows(9, Some(3), 3);
    let gap = turn_follows(9, Some(4), 3);
    let orphan = turn_follows(9, None, 3);
    let repeated = turn_follows(3, Some(3), 3);
    assert(first && next && !gap && !orphan && !repeated); // checks segment_turn_order_rule with agent_log_segment_client::turns_name_the_one_before in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn the_projection_knows_no_later_turn() {
    let none = last_turn(None, 0);
    let known = last_turn(Some(9), 9);
    let missing = last_turn(Some(9), 3);
    assert(none && known && !missing); // checks segment_last_turn_rule with agent_log_segment_client::the_projection_knows_no_later_turn in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn a_reply_belongs_to_its_agent(own: &str, other: &str)
    requires own@ != other@,
{
    let reply = preview_message(own, own, 9, Some(MessageEvidence { sequence: 9, turn: 4, role: MessageRole::Agent }));
    let foreign = preview_message(other, own, 9, Some(MessageEvidence { sequence: 9, turn: 4, role: MessageRole::Agent }));
    let owner = preview_message(own, own, 9, Some(MessageEvidence { sequence: 9, turn: 4, role: MessageRole::Owner }));
    let moved = preview_message(own, own, 9, Some(MessageEvidence { sequence: 8, turn: 4, role: MessageRole::Agent }));
    let absent = preview_message(own, own, 9, None);
    assert(reply == Some(4u64) && foreign is None && owner is None && moved is None && absent is None); // checks segment_preview_message_rule with agent_log_segment_client::a_reply_belongs_to_its_agent in agent_log_segment_reads::a_page_keeps_its_rows_turns_and_bytes
}

pub fn only_a_segmented_log_has_a_projection() {
    let segmented = usage_source(true);
    let legacy = usage_source(false);
    assert(segmented is Captured && legacy is Legacy); // checks segment_usage_source_rule with agent_log_segment_client::only_a_segmented_log_has_a_projection in agent_log_segment_reads::usage_comes_from_the_projection_of_a_segmented_log
}

proof fn admits_snapshot_returns_one_answer<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    expected: &'a A,
    current: &'a A,
    permits: F,
    answer: bool,
    alternative: bool,
)
    requires
        segment_snapshot_admission_answers_once(expected, current, permits),
        segment_snapshot_admission_rule(expected, current, permits, answer),
        segment_snapshot_admission_rule(expected, current, permits, alternative),
    ensures
        answer == alternative,
{
}

proof fn retains_row_returns_one_answer<F: FnOnce() -> bool>(
    selected: bool,
    done: F,
    answer: bool,
    alternative: bool,
)
    requires
        segment_retained_row_answers_once(selected, done),
        segment_retained_row_rule(selected, done, answer),
        segment_retained_row_rule(selected, done, alternative),
    ensures
        answer == alternative,
{
}

proof fn preview_end_returns_one_answer<R, F: Fn(&R) -> bool>(
    result: Option<R>,
    exceeded: F,
    answer: PreviewEnd<R>,
    alternative: PreviewEnd<R>,
)
    requires
        segment_preview_end_answers_once(&result, exceeded),
        segment_preview_end_rule(result, exceeded, answer),
        segment_preview_end_rule(result, exceeded, alternative),
    ensures
        answer == alternative,
{
}

proof fn page_agent_returns_one_answer<'a, A, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a A) -> u64>(
    stored: &'a A,
    authorized: &'a A,
    equal: F,
    last: G,
    export: bool,
    answer: PageAgent,
    alternative: PageAgent,
)
    requires
        segment_page_agent_answers_once(stored, authorized, equal, last, export),
        segment_page_agent_rule(stored, authorized, equal, last, export, answer),
        segment_page_agent_rule(stored, authorized, equal, last, export, alternative),
    ensures
        answer == alternative,
{
}

}
