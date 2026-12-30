use cma_core_store::legacy_command_reconciliation::rules::*;
use vstd::prelude::*;

verus! {
    fn bounded(message: bool, first: bool, dispatch: u64, turn: u64, head: u64) {
        let exact = bounded_prefix(true, false, 7, 8, 7);
        assert(exact); // checks legacy_bounded_rule with legacy_command_reconciliation_client::bounded in legacy_command_reconciliation::only_the_later_messages_adjacent_turn_uses_a_prefix
        let overflow = bounded_prefix(true, false, u64::MAX, 0, u64::MAX);
        assert(!overflow);
        let result = bounded_prefix(message, first, dispatch, turn, head);
        assert(result <==> message && !first && turn as int == dispatch as int + 1 && dispatch <= head);
    }

    fn sequence(expected: Option<u64>, observed: u64) {
        let exact = sequence_matches(Some(8), 8);
        assert(exact);
        let gap = sequence_matches(Some(8), 9);
        assert(!gap); // checks legacy_sequence_rule with legacy_command_reconciliation_client::sequence in legacy_command_reconciliation::a_gap_duplicate_or_extra_row_refuses_the_interval
        let result = sequence_matches(expected, observed);
        assert(result <==> expected == Some(observed));
    }

    fn point(prior: Option<u64>, sequence: u64, dispatch: bool, turn: bool, unusable: bool) {
        let exact = observe_point(None, 7, true, false, true);
        assert(exact == PointAction::Contradiction(7)); // checks legacy_point_rule with legacy_command_reconciliation_client::point in legacy_command_reconciliation::contradiction_keeps_its_coordinate_even_after_a_fold_error
        let invalid = observe_point(None, 7, false, false, true);
        assert(invalid == PointAction::Skip);
        let action = observe_point(prior, sequence, dispatch, turn, unusable);
        if let Some(first) = prior {
            assert(action == PointAction::Contradiction(first));
        } else {
            assert((action == PointAction::Contradiction(sequence)) <==> (dispatch || turn));
        }
        assert((action == PointAction::Feed) <==> (prior.is_none() && !dispatch && !turn && !unusable));
    }

    fn finish(contradiction: Option<u64>, unusable: bool) {
        let exact = evidence_result(Some(7), true);
        assert(exact == EvidenceResult::Contradiction(7)); // checks legacy_result_rule with legacy_command_reconciliation_client::finish in legacy_command_reconciliation::contradiction_precedes_unavailable_evidence
        let absent = evidence_result(None, true);
        assert(absent == EvidenceResult::Unavailable);
        let result = evidence_result(contradiction, unusable);
        assert((result == EvidenceResult::Complete) <==> contradiction.is_none() && !unusable);
        if let EvidenceResult::Contradiction(at) = result { assert(contradiction == Some(at)); }
    }
}
