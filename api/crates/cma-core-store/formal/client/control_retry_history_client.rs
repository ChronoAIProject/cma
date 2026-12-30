use cma_core_store::control_retry_history::rules::*;
use vstd::prelude::*;

verus! {
    fn append(duplicate: bool, last: u64) {
        let exact = retry_append(false, 7);
        assert(exact == Append::At(8)); // checks retry_append_rule with control_retry_history_client::append in control_retry_history::only_a_new_failure_advances_the_retry_sequence
        let repeated = retry_append(true, u64::MAX);
        assert(repeated == Append::AlreadyRecorded);
        if let Append::At(next) = retry_append(duplicate, last) { assert(!duplicate && next as int == last as int + 1); }
    }

    fn marker(expected: ExpectedMarker, stored: StoredMarker) {
        let proof = ExpectedMarker {operation: "stop", fence: Some(4), sequence: 7};
        let old = StoredMarker {operation: Some("stop"), fence: Some(3), sequence: Some(7)};
        let stale = marker_matches(proof, old);
        assert(!stale); // checks retry_marker_rule with control_retry_history_client::marker in control_retry_history::stored_retry_must_match_operation_fence_and_tail
        let proof = ExpectedMarker {operation: "stop", fence: None, sequence: 7};
        let exact = StoredMarker {operation: Some("stop"), fence: None, sequence: Some(7)};
        let matches = marker_matches(proof, exact);
        assert(matches);
        let (operation, fence, sequence) = (expected.operation, expected.fence, expected.sequence);
        let (saved_op, saved_fence, saved_sequence) = (stored.operation, stored.fence, stored.sequence);
        if marker_matches(expected, stored) {
            assert(saved_op.is_some() && saved_op.unwrap()@ == operation@);
            assert(saved_fence == fence && saved_sequence == Some(sequence));
        }
    }

    fn witness(normalized: bool, raw: bool, expected: u64, certified: u64) {
        let stale = witness_matches(true, false, 7, 7);
        assert(!stale); // checks retry_witness_rule with control_retry_history_client::witness in control_retry_history::reuse_requires_both_witnesses_and_the_current_head
        let exact = witness_matches(true, true, 7, 7);
        assert(exact);
        if witness_matches(normalized, raw, expected, certified) { assert(normalized && raw && expected == certified); }
    }

    fn history(read: Option<(bool, u64)>) {
        let stale = reuse_summary(Some((false, 7u64)));
        assert(stale == Trusted::Conflict); // checks retry_history_rule with control_retry_history_client::history in control_retry_history::mismatched_trusted_tail_refuses_without_falling_back
        let exact = reuse_summary(Some((true, 7u64)));
        assert(exact == Trusted::Reuse(7u64));
        if let Trusted::Reuse(summary) = reuse_summary(read) { assert(read == Some((true, summary))); }
    }
}
