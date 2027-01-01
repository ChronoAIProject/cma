use cma_core_store::conversation_receipt_replay::{
    receipt_agent_query, receipt_includes, receipt_progress, receipt_row, receipt_tail_matches, ReceiptRow, ReceiptState,
};
use cma_core_store::conversation_receipt_replay::rules::{
    receipt_agent_holds, receipt_command_holds, receipt_record_holds,
};
use vstd::prelude::*;

verus! {
    fn check_receipt_tail(head: u64, tail: Option<u64>, observed: usize, count: usize) {
        let stale = receipt_tail_matches(8, Some(7), 2, 2);
        assert(!stale); // checks receipt_tail_rule with conversation_receipt_replay_client::check_receipt_tail in conversation_receipt_replay::replay_compares_the_original_count_and_tail
        let exact = receipt_tail_matches(8, Some(8), 2, 2);
        assert(exact);
        let result = receipt_tail_matches(head, tail, observed, count);
        assert(result == (tail == Some(head) && observed == count));
    }

    fn check_receipt_cutoff(sequence: u64, first: u64) {
        let before = receipt_includes(6, 7);
        assert(!before); // checks receipt_scan_rule with conversation_receipt_replay_client::check_receipt_cutoff in conversation_receipt_replay::replay_scan_includes_the_original_first_sequence
        let at = receipt_includes(7, 7);
        assert(at);
        let result = receipt_includes(sequence, first);
        assert(result == (sequence >= first));
    }

    fn check_receipt_row(row: ReceiptRow) {
        let gap = receipt_row(ReceiptRow { observed: 6, expected: 7, content_matches: false });
        assert(gap == ReceiptState::Missing); // checks receipt_row_rule with conversation_receipt_replay_client::check_receipt_row in conversation_receipt_replay::replay_preserves_the_first_sequence_or_payload_difference
        let mismatch = receipt_row(ReceiptRow { observed: 7, expected: 7, content_matches: false });
        assert(mismatch == ReceiptState::Conflicting);
        let matched = receipt_row(ReceiptRow { observed: 7, expected: 7, content_matches: true });
        assert(matched == ReceiptState::Exact);
        let result = receipt_row(row);
        if let ReceiptState::Conflicting = result {
            assert(row.observed == row.expected && !row.content_matches);
        }
    }

    fn check_receipt_progress(prior: ReceiptState, row: ReceiptRow) {
        let prior_gap = receipt_progress(ReceiptState::Missing, ReceiptRow { observed: 7, expected: 7, content_matches: false });
        assert(prior_gap == ReceiptState::Missing); // checks receipt_progress_rule with conversation_receipt_replay_client::check_receipt_progress in conversation_receipt_replay::replay_preserves_the_first_sequence_or_payload_difference
        let fresh = receipt_progress(ReceiptState::Exact, ReceiptRow { observed: 7, expected: 7, content_matches: true });
        assert(fresh == ReceiptState::Exact);
        let result = receipt_progress(prior, row);
        match prior {
            ReceiptState::Missing => assert(result == ReceiptState::Missing),
            ReceiptState::Conflicting => assert(result == ReceiptState::Conflicting),
            ReceiptState::Exact => {
                if let ReceiptState::Exact = result {
                    assert(row.observed == row.expected && row.content_matches);
                }
            }
        }
    }

    fn check_receipt_agent_query(agent: &str) {
        proof! { reveal_strlit("_id"); reveal_strlit("agt_requested"); }
        let query = receipt_agent_query("agt_requested");
        assert(query.0@ == "_id"@); // checks receipt_agent_query_rule with conversation_receipt_replay_client::check_receipt_agent_query in conversation_receipt_replay::receipt_query_keeps_the_exact_agent_key
        assert(query.1@ == "agt_requested"@);
        let actual = receipt_agent_query(agent);
        assert(actual.0@ == "_id"@ && actual.1@ == agent@);
    }

    fn check_receipt_agent_holds() {
        let changed = receipt_agent_holds(false, false);
        let exact = receipt_agent_holds(false, true);
        let segmented = receipt_agent_holds(true, false);
        assert(!changed && exact && segmented); // checks receipt_agent_holds_rule with conversation_receipt_replay_client::check_receipt_agent_holds in conversation_receipt_readback::only_a_segmented_log_proves_itself
    }

    fn check_receipt_command_holds() {
        let missing = receipt_command_holds(None);
        let other = receipt_command_holds(Some(false));
        let same = receipt_command_holds(Some(true));
        assert(!missing && !other && same); // checks receipt_command_holds_rule with conversation_receipt_replay_client::check_receipt_command_holds in conversation_receipt_readback::a_missing_command_proves_nothing
    }

    fn check_receipt_record_holds() {
        let both = receipt_record_holds(true, true);
        let other_rows = receipt_record_holds(true, false);
        let other_agent = receipt_record_holds(false, true);
        assert(both && !other_rows && !other_agent); // checks receipt_record_holds_rule with conversation_receipt_replay_client::check_receipt_record_holds in conversation_receipt_readback::a_segmented_record_names_its_agent_and_its_rows
    }
}
