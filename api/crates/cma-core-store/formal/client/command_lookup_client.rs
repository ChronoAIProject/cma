use cma_core_store::command_lookup::rules::*;
use vstd::prelude::*;

verus! {
    fn keys(scope: &str, digest: &str, event: &str) {
        let selected = filter_plan(Lookup::Admission {scope: "scope-value", key_sha256: "digest"});
        assert(selected.secondary.is_some()); // checks command_lookup_filter_rule with command_lookup_client::keys in command_lookup::each_command_lookup_uses_only_its_original_stored_key
        assert(selected.primary.0@ == "scope"@ && selected.primary.1@ == "scope-value"@);
        assert(selected.secondary.unwrap().0@ == "key_sha256"@ && selected.secondary.unwrap().1@ == "digest"@);
        let id = filter_plan(Lookup::Id("cmd"));
        assert(id.primary.0@ == "_id"@ && id.secondary.is_none());
        let exact = filter_plan(Lookup::Admission {scope, key_sha256: digest});
        assert(exact.primary.1@ == scope@ && exact.secondary.unwrap().1@ == digest@);
        let by_event = filter_plan(Lookup::ExternalEvent(event));
        assert(by_event.primary.0@ == "external_event_key"@ && by_event.primary.1@ == event@ && by_event.secondary.is_none());
    }

    fn sidecar(cancel: bool, outcome: bool, recheck: bool) {
        let orphan = cancellation_presence(false, true, false);
        assert(orphan == Sidecar::Corrupt); // checks cancellation_presence_rule with command_lookup_client::sidecar in command_lookup::orphan_cutoff_and_mismatched_stop_authority_refuse
        let missing = cancellation_presence(false, false, false);
        assert(missing == Sidecar::Absent);
        let result = cancellation_presence(cancel, outcome, recheck);
        assert((result == Sidecar::Validate) <==> cancel);
        assert((result == Sidecar::Corrupt) <==> !cancel && (outcome || recheck));
    }

    fn coordinate(value: Option<i64>) {
        let first = positive_coordinate(Some(1));
        assert(first == Some(1)); // checks cancellation_coordinate_rule with command_lookup_client::coordinate in command_lookup::cancellation_coordinates_are_strictly_positive_signed_values
        let zero = positive_coordinate(Some(0));
        assert(zero.is_none());
        let result = positive_coordinate(value);
        assert(result.is_some() <==> value.is_some() && value.unwrap() > 0);
        if let Some(coordinate) = result { assert(coordinate as int == value.unwrap() as int); }
    }

    fn outcome(completed: bool, field: OutcomeField) {
        let require = outcome_plan(true, OutcomeField::Document);
        assert(require == OutcomePlan::Validate); // checks cancellation_outcome_plan_rule with command_lookup_client::outcome in command_lookup::completed_stop_needs_a_cutoff_past_every_retained_point
        let missing = outcome_plan(true, OutcomeField::Missing);
        assert(missing == OutcomePlan::Repair);
        let next = outcome_plan(completed, field);
        assert((next == OutcomePlan::Validate) <==> completed && field == OutcomeField::Document);
        assert((next == OutcomePlan::Unexpected) <==> !completed && field != OutcomeField::Missing);
    }

    fn authority(expected: ExpectedCancel, stored: CancelEvidence) {
        let original = ExpectedCancel {turn: 5, deadline: "time", operation: "stop", generation: 3};
        let exact = CancelEvidence {interrupt: true, turn: Some(5), deadline: Some("time"), operation: Some("stop"), dispatch_generation: Some(3)};
        let current = authority_matches(original, exact);
        assert(current); // checks cancellation_authority_rule with command_lookup_client::authority in command_lookup::orphan_cutoff_and_mismatched_stop_authority_refuse
        let stale = authority_matches(original, CancelEvidence {dispatch_generation: Some(4), ..exact});
        assert(!stale);
        if authority_matches(expected, stored) {
            assert(stored.turn == Some(expected.turn) && expected.turn > 0);
            assert(stored.operation.is_some() && stored.operation.unwrap()@ == expected.operation@);
            assert(stored.dispatch_generation.is_some() ==> stored.dispatch_generation.unwrap() == expected.generation);
        }
    }

    fn cutoff(expected: ExpectedCutoff, stored: OutcomeEvidence) {
        let mark = ExpectedCutoff {operation: "stop", turn: 5, generation: 3, admitted: 6, dispatched: Some(8), observed: Some(11)};
        let exact = OutcomeEvidence {operation: Some("stop"), fence: Some(2), cursor: Some(12), turn: Some(5), generation: Some(3), valid_time: true};
        let ahead = cutoff_matches(mark, exact);
        assert(ahead); // checks cancellation_cutoff_rule with command_lookup_client::cutoff in command_lookup::completed_stop_needs_a_cutoff_past_every_retained_point
        let same = cutoff_matches(mark, OutcomeEvidence {cursor: Some(11), ..exact});
        assert(!same);
        if cutoff_matches(expected, stored) {
            assert(stored.cursor.is_some() && stored.cursor.unwrap() > expected.admitted);
            assert(expected.dispatched.is_some() ==> stored.cursor.unwrap() > expected.dispatched.unwrap());
            assert(expected.observed.is_some() ==> stored.cursor.unwrap() > expected.observed.unwrap());
            assert(stored.generation == Some(expected.generation) && stored.turn == Some(expected.turn));
        }
    }
}
