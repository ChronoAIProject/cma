use cma_conversation_domain::output_evidence::{
    has_open_message, inside_output_turn, matches_certified_turn, matches_open_message, matches_output_capture,
    output_counters_continue, tool_point_valid, validate_indexed_change, IndexedToolChangeError, OutputHead,
    ToolPointRefusal, TurnReferences,
};
use cma_conversation_domain::output_pages::{
    output_points_match, valid_output_change_coverage, valid_output_change_row, valid_output_page_bound,
    valid_output_point_references, valid_output_source_coverage, valid_output_source_row, OutputPageKind,
};
use cma_conversation_domain::turn_points::{
    matches_prewrite_point, matches_turn_end, matches_turn_point, matches_usage_point, TurnEndPoint, UsagePoint,
};

verus! {

pub fn check_output_page_bound(kind: OutputPageKind, limit: u16) {
    let actual = valid_output_page_bound(kind, limit);
    let empty = valid_output_page_bound(OutputPageKind::Changes, 0);
    let exact = valid_output_page_bound(OutputPageKind::Changes, 8);
    let extra = valid_output_page_bound(OutputPageKind::Changes, 9);
    let points = valid_output_page_bound(OutputPageKind::Source, 32);
    let beyond = valid_output_page_bound(OutputPageKind::Source, 33);
    let ghost bounded = actual && kind is Changes ==> 0 < limit <= 8;
    assert(bounded && !empty && exact && !extra && points && !beyond); // checks output_page_bound_rule with check_output_page_bound in output_pages::indexed_page_bounds_keep_the_two_budgets
}

pub fn check_output_change_coverage(changes: u64, from: u64, limit: u16, returned: usize) {
    let actual = valid_output_change_coverage(changes, from, limit, returned);
    let full = valid_output_change_coverage(20, 2, 8, 8);
    let short = valid_output_change_coverage(20, 18, 8, 2);
    let incomplete = valid_output_change_coverage(20, 18, 8, 1);
    let past = valid_output_change_coverage(20, 21, 8, 0);
    let ghost bounded = actual ==> from <= changes && from as int + returned as int <= changes;
    assert(bounded && full && short && !incomplete && !past); // checks output_change_coverage_rule with check_output_change_coverage in output_pages::ordinal_pages_cover_the_exact_remaining_interval
}

pub fn check_output_source_coverage(turn: u64, through: u64, after: u64, limit: u16, returned: usize) {
    let actual = valid_output_source_coverage(turn, through, after, limit, returned);
    let boundary = valid_output_source_coverage(5, 12, 4, 8, 8);
    let early = valid_output_source_coverage(5, 12, 3, 8, 8);
    let empty = valid_output_source_coverage(5, 12, 12, 8, 0);
    let past = valid_output_source_coverage(5, 12, 13, 8, 0);
    let ghost bounded = actual ==> turn as int - 1 <= after <= through;
    assert(bounded && boundary && !early && empty && !past); // checks output_source_coverage_rule with check_output_source_coverage in output_pages::source_pages_keep_the_original_turn_and_head
}

pub fn check_output_point_references(sequences: &[u64]) {
    let actual = valid_output_point_references(sequences);
    let good = [1u64, 5, 7];
    let duplicate = [1u64, 5, 5];
    let descending = [1u64, 5, 2];
    let empty: [u64; 0] = [];
    let accepted = valid_output_point_references(&good);
    let repeated = valid_output_point_references(&duplicate);
    let reversed = valid_output_point_references(&descending);
    let absent = valid_output_point_references(&empty);
    let ghost ordered = actual ==> forall |i: int| 0 < i < sequences@.len() ==> sequences@[i - 1] < #[trigger] sequences@[i];
    assert(ordered && accepted && !repeated && !reversed && !absent); // checks output_point_references_rule with check_output_point_references in output_pages::point_requests_refuse_empty_duplicate_and_unordered_references
}

pub fn check_output_points(requested: &[u64], returned: &[u64], through: u64) {
    let actual = output_points_match(requested, returned, true, through);
    let rows = [5u64, 7];
    let other = [5u64, 6];
    let exact = output_points_match(&rows, &rows, true, 7);
    let foreign = output_points_match(&rows, &rows, false, 7);
    let beyond = output_points_match(&rows, &rows, true, 6);
    let different = output_points_match(&rows, &other, true, 7);
    proof {
        assert(rows@[1] == 7 && other@[1] == 6);
    }
    let ghost same = actual ==> returned@ == requested@;
    assert(same && exact && !foreign && !beyond && !different); // checks output_points_rule with check_output_points in output_pages::point_reads_return_exactly_the_requested_rows
}

pub fn check_output_source_row() {
    let first = valid_output_source_row(4, 0, 5, true);
    let second = valid_output_source_row(4, 1, 6, true);
    let gap = valid_output_source_row(4, 1, 7, true);
    let repeated = valid_output_source_row(4, 0, 4, true);
    let foreign = valid_output_source_row(4, 0, 5, false);
    assert(first && second && !gap && !repeated && !foreign); // checks output_source_row_rule with check_output_source_row in output_pages::page_rows_follow_their_position_without_a_gap
}

pub fn check_output_change_row() {
    let first = valid_output_change_row(4, 0, 4, true);
    let second = valid_output_change_row(4, 1, 5, true);
    let gap = valid_output_change_row(4, 1, 6, true);
    let earlier = valid_output_change_row(4, 0, 3, true);
    let other_turn = valid_output_change_row(4, 0, 4, false);
    assert(first && second && !gap && !earlier && !other_turn); // checks output_change_row_rule with check_output_change_row in output_pages::page_rows_follow_their_position_without_a_gap
}

pub fn check_output_capture() {
    let head = OutputHead { through: 9, runtime_generation: Some(2), active_turn: Some(5) };
    let later = OutputHead { through: 10, ..head };
    let replaced = OutputHead { runtime_generation: Some(3), ..head };
    let idle = OutputHead { active_turn: None, ..head };
    let exact = matches_output_capture(true, head, head, Some(5), Some(5), Some(5));
    let whole = matches_output_capture(true, idle, idle, None, None, None);
    let foreign = matches_output_capture(false, head, head, Some(5), Some(5), Some(5));
    let moved = matches_output_capture(true, later, head, Some(5), Some(5), Some(5));
    let restarted = matches_output_capture(true, replaced, head, Some(5), Some(5), Some(5));
    let ended = matches_output_capture(true, idle, head, Some(5), Some(5), Some(5));
    let unindexed = matches_output_capture(true, head, head, Some(5), None, Some(5));
    assert(exact && whole && !foreign && !moved && !restarted && !ended && !unindexed); // checks output_capture_rule with check_output_capture in output_evidence::a_reader_must_describe_the_exact_capture
}

pub fn check_certified_turn() {
    let rows = TurnReferences { terminal: Some(9), usage: Some(7), prewrite: None, legacy_model_known: false };
    let other = TurnReferences { usage: Some(6), ..rows };
    let exact = matches_certified_turn(true, 9, 9, rows, rows);
    let foreign = matches_certified_turn(false, 9, 9, rows, rows);
    let ahead = matches_certified_turn(true, 10, 9, rows, rows);
    let different = matches_certified_turn(true, 9, 9, rows, other);
    assert(exact && !foreign && !ahead && !different); // checks certified_turn_rule with check_certified_turn in output_evidence::an_index_and_its_facts_name_the_same_original_rows
}

pub fn check_output_source() {
    let first = inside_output_turn(5, 9, 6);
    let last = inside_output_turn(5, 9, 9);
    let start = inside_output_turn(5, 9, 5);
    let beyond = inside_output_turn(5, 9, 10);
    assert(first && last && !start && !beyond); // checks output_source_rule with check_output_source in output_evidence::a_change_comes_from_a_row_of_its_turn
}

pub fn check_output_counters(after: AgentOutputTotals, before: AgentOutputTotals) {
    let actual = output_counters_continue(after, before);
    let same = output_counters_continue(after, after);
    let ghost equal = actual ==> after == before;
    assert(equal && same); // checks output_counters_rule with check_output_counters in output_evidence::neighboring_changes_share_their_counters
}

pub fn check_indexed_tool_change(
    tool: &AgentToolOutputState,
    source: u64,
    old: &AgentOutputTotals,
    next: &AgentOutputTotals,
) {
    let result = validate_indexed_change(tool, source, tool.item_ordinal, old, next);
    let ghost counted = result is Ok ==> next.messages == old.messages
        && next.text.open_bytes == old.text.open_bytes
        && (tool.start_sequence < source ==> next.tool_starts == old.tool_starts
            && next.tool_finishes as int == old.tool_finishes as int + 1);
    let original = AgentToolOutputState {
        call_id: String::from("call"), turn_sequence: 5, item_ordinal: 1, start_sequence: 7,
        output_sequence: None, terminal_sequence: Some(7),
    };
    let text = AgentTextOutputTotals { deltas: 1, finished: 0, open_bytes: 3 };
    let before = AgentOutputTotals {
        items: 1, messages: 0, nonempty_messages: 0, tool_starts: 0, tool_finishes: 0, text,
    };
    let closed = AgentOutputTotals {
        items: 1, messages: 1, nonempty_messages: 1, tool_starts: 0, tool_finishes: 0,
        text: AgentTextOutputTotals { deltas: 1, finished: 1, open_bytes: 0 },
    };
    let after = AgentOutputTotals { items: 2, tool_starts: 1, tool_finishes: 1, ..closed };
    let start_and_finish = validate_indexed_change(&original, 7, 1, &closed, &after);
    let future = validate_indexed_change(&original, 6, 1, &before, &before);
    let open = validate_indexed_change(&original, 7, 1, &before, &before);
    let wrong_counters = validate_indexed_change(&original, 7, 1, &closed, &closed);
    let unrelated = validate_indexed_change(&original, 8, 1, &closed, &after);
    assert(counted && start_and_finish is Ok && future == Err::<(), _>(IndexedToolChangeError::References) && open == Err::<(), _>(IndexedToolChangeError::Item) && wrong_counters == Err::<(), _>(IndexedToolChangeError::Counters) && unrelated == Err::<(), _>(IndexedToolChangeError::Unrelated)); // checks indexed_tool_change_result with check_indexed_tool_change in output_evidence::tool_counter_changes_keep_original_points_and_refusal_order
}

pub fn check_tool_point() {
    let start = tool_point_valid(true, false, "call", AgentOutputEvent::ToolStarted { call_id: "call", status: "running" });
    let finish = tool_point_valid(false, true, "call", AgentOutputEvent::ToolUpdated { call_id: "call", status: "failed", output: false });
    let no_start = tool_point_valid(true, false, "call", AgentOutputEvent::ToolOutput { call_id: "call" });
    let text = tool_point_valid(false, false, "call", AgentOutputEvent::Other);
    let foreign = tool_point_valid(false, false, "call", AgentOutputEvent::ToolOutput { call_id: "other" });
    let unfinished = tool_point_valid(false, true, "call", AgentOutputEvent::ToolOutput { call_id: "call" });
    proof {
        reveal_strlit("call");
        reveal_strlit("other");
        assert("call"@.len() != "other"@.len());
    }
    assert(start is Ok && finish is Ok && no_start == Err::<(), _>(ToolPointRefusal::Start) && text == Err::<(), _>(ToolPointRefusal::Kind) && foreign == Err::<(), _>(ToolPointRefusal::Call) && unfinished == Err::<(), _>(ToolPointRefusal::Terminal)); // checks tool_point_rule with check_tool_point in output_evidence::tool_rows_start_update_and_finish_the_named_call
}

pub fn check_open_message() {
    let open = AgentTextOutputTotals { deltas: 1, finished: 0, open_bytes: 3 };
    let closed = AgentTextOutputTotals { deltas: 1, finished: 1, open_bytes: 0 };
    let active = has_open_message(Some(5), 5, open);
    let finished = has_open_message(Some(5), 5, closed);
    let other = has_open_message(Some(6), 5, open);
    let idle = has_open_message(None, 5, open);
    assert(active && !finished && !other && !idle); // checks open_message_rule with check_open_message in output_evidence::only_the_active_turn_has_an_open_message
}

pub fn check_open_message_extent() {
    let open = AgentTextOutputTotals { deltas: 1, finished: 0, open_bytes: 3 };
    let exact = matches_open_message(open, 3);
    let short = matches_open_message(open, 2);
    let long = matches_open_message(open, 4);
    assert(exact && !short && !long); // checks open_message_extent_rule with check_open_message_extent in output_evidence::only_the_active_turn_has_an_open_message
}

pub fn check_turn_point() {
    let exact = matches_turn_point(5, Some(5), true);
    let other_turn = matches_turn_point(5, Some(6), true);
    let other_facts = matches_turn_point(5, Some(5), false);
    let other_kind = matches_turn_point(5, None, true);
    assert(exact && !other_turn && !other_facts && !other_kind); // checks turn_point_rule with check_turn_point in turn_points::certified_rows_name_their_turn
}

pub fn check_usage_point() {
    let last = matches_usage_point(5, UsagePoint::Final { input: 3, output: 4 }, Some((3, 4)));
    let update = matches_usage_point(5, UsagePoint::Update { turn: Some(5), input: 3, output: 4 }, Some((3, 4)));
    let nothing = matches_usage_point(5, UsagePoint::Update { turn: Some(6), input: 3, output: 4 }, None);
    let other_turn = matches_usage_point(5, UsagePoint::Update { turn: Some(6), input: 3, output: 4 }, Some((3, 4)));
    let undated = matches_usage_point(5, UsagePoint::Update { turn: None, input: 3, output: 4 }, Some((3, 4)));
    let changed = matches_usage_point(5, UsagePoint::Final { input: 3, output: 5 }, Some((3, 4)));
    assert(last && update && nothing && !other_turn && !undated && !changed); // checks usage_point_rule with check_usage_point in turn_points::usage_rows_report_the_certified_tokens
}

pub fn check_turn_end_point() {
    let completed = matches_turn_end(5, TurnEndPoint::Completed { turn: 5 }, true, true);
    let failed = matches_turn_end(5, TurnEndPoint::Failed { turn: 5, certified: true }, false, true);
    let interrupted = matches_turn_end(5, TurnEndPoint::Interrupted { turn: 5, certified: true }, false, true);
    let unsourced = matches_turn_end(5, TurnEndPoint::Completed { turn: 5 }, false, true);
    let later = matches_turn_end(5, TurnEndPoint::Completed { turn: 5 }, true, false);
    let other_failure = matches_turn_end(5, TurnEndPoint::Failed { turn: 5, certified: false }, false, true);
    let other_turn = matches_turn_end(5, TurnEndPoint::Interrupted { turn: 6, certified: true }, false, true);
    let other_kind = matches_turn_end(5, TurnEndPoint::Other, true, true);
    assert(completed && failed && interrupted && !unsourced && !later && !other_failure && !other_turn && !other_kind); // checks turn_end_point_rule with check_turn_end_point in turn_points::terminal_rows_repeat_the_certified_end
}

pub fn check_prewrite_point() {
    let exact = matches_prewrite_point(5, Some(4), true);
    let distant = matches_prewrite_point(5, Some(3), true);
    let same = matches_prewrite_point(5, Some(5), true);
    let undated = matches_prewrite_point(5, Some(4), false);
    let other_kind = matches_prewrite_point(5, None, true);
    let last = matches_prewrite_point(0, Some(u64::MAX), true);
    assert(exact && !distant && !same && !undated && !other_kind && !last); // checks prewrite_point_rule with check_prewrite_point in turn_points::a_failure_before_the_write_is_adjacent_to_its_turn
}

}
