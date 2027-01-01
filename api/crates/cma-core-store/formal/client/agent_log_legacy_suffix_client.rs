use cma_core_store::agent_log_segments::capture_legacy::suffix_rules::{
    membership_matches, replay_row, reply_action, row_membership, suffix_limit, suffix_row, suffix_step,
    ReplyAction, SuffixEvent, SuffixStep,
};
use cma_core_store::agent_log_codec::turn::StoredOrdinal;
use vstd::prelude::*;

verus! {

fn suffix_reserves_creation_and_reuses_only_remaining_reads() {
    let full = suffix_limit(128, 0);
    let charged = suffix_limit(128, 3);
    let empty = suffix_limit(128, 129);
    assert(full == 127 && charged == 124 && empty == 0); // checks legacy_suffix_limit_rule with suffix_reserves_creation_and_reuses_only_remaining_reads in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
}

fn reverse_traversal_checks_turn_order_and_idle_boundary() {
    let enter = suffix_step(130, None, false, SuffixEvent::Terminal(128));
    let overlapping = suffix_step(130, Some(129), false, SuffixEvent::Terminal(128));
    let message = suffix_step(129, Some(128), false, SuffixEvent::Message);
    let start = suffix_step(128, Some(128), false, SuffixEvent::Start(128));
    let boundary = suffix_step(127, None, true, SuffixEvent::Terminal(125));
    let open = suffix_step(127, None, false, SuffixEvent::Terminal(125));
    assert((enter matches SuffixStep::Enter(128)) && overlapping is Corrupt // checks legacy_suffix_step_rule with reverse_traversal_checks_turn_order_and_idle_boundary in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
        && (message matches SuffixStep::Message(128)) && start is ValidateStart
        && boundary is Boundary && (open matches SuffixStep::Enter(125)));
}

fn recorded_terminal_membership_comes_from_the_terminal_itself() {
    let exact = membership_matches(&SuffixEvent::Terminal(8), Some(9), 8);
    let wrong = membership_matches(&SuffixEvent::Terminal(8), Some(9), 9);
    let other = membership_matches(&SuffixEvent::Message, Some(9), 9);
    assert(exact && !wrong && other); // checks legacy_suffix_membership_rule with recorded_terminal_membership_comes_from_the_terminal_itself in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
}

fn reverse_scan_rejects_gaps_foreign_rows_and_invalid_timestamps() {
    proof {
        reveal_strlit("agt_fixture");
        reveal_strlit("agt_other");
    }
    let valid = suffix_row("agt_fixture", "agt_fixture", 8, 8, true);
    let gap = suffix_row("agt_fixture", "agt_fixture", 8, 7, true);
    let foreign = suffix_row("agt_fixture", "agt_other", 8, 8, true);
    let invalid = suffix_row("agt_fixture", "agt_fixture", 8, 8, false);
    assert(valid && !gap && !foreign && !invalid); // checks legacy_suffix_row_rule with reverse_scan_rejects_gaps_foreign_rows_and_invalid_timestamps in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
}

fn descending_messages_keep_the_first_usable_reply() {
    let retain = reply_action(Some(19u64));
    let read = reply_action(None::<u64>);
    assert((retain matches ReplyAction::Retain(19)) && read is Normalize); // checks legacy_suffix_reply_action_rule with descending_messages_keep_the_first_usable_reply in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
}

fn replay_keeps_only_rows_inside_the_enclosing_turn() {
    let inside = replay_row(Some(8), 9u64);
    let idle = replay_row(None, 9u64);
    assert(inside == Some(9u64) && idle == None); // checks legacy_suffix_replay_row_rule with replay_keeps_only_rows_inside_the_enclosing_turn in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
}

fn every_stored_ordinal_needs_its_enclosing_turn() {
    let missing = row_membership(StoredOrdinal::Missing, &SuffixEvent::Message, Some(9), None);
    let null = row_membership(StoredOrdinal::Null, &SuffixEvent::Message, Some(9), None);
    let unnamed = row_membership(StoredOrdinal::Int64(2), &SuffixEvent::Message, Some(9), None);
    let foreign = row_membership(StoredOrdinal::Int32(2), &SuffixEvent::Message, Some(9), Some(8));
    let malformed = row_membership(StoredOrdinal::Other, &SuffixEvent::Message, Some(9), None);
    let named = row_membership(StoredOrdinal::Other, &SuffixEvent::Message, Some(9), Some(9));
    assert(missing && null && !unnamed && !foreign && !malformed && named); // checks legacy_suffix_row_membership_rule with every_stored_ordinal_needs_its_enclosing_turn in agent_log_bson_views::a_suffix_row_with_any_ordinal_names_its_turn
}

}
