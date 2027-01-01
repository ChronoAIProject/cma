use cma_core_store::segment_indexed_turn::rules::{
    indexed_turn_record_rule, indexed_turn_validation_rule, output_metadata, point_request, required_turn_record,
    source_matches, turn_in_snapshot, turn_index_matches, turn_refusal_answers_once, turn_validation_answers_once,
    validate_turn_evidence, FollowingPoint, TurnStart,
};
use vstd::prelude::*;

verus! {
    fn admission(turn: u64, through: u64) {
        let zero = turn_in_snapshot(0, 1);
        assert(!zero); // checks indexed_turn_admission_rule with segment_indexed_turn_client::admission in segment_indexed_turn::admission_refuses_zero_and_beyond_snapshot
        let edge = turn_in_snapshot(8, 8);
        assert(edge);
        let valid = turn_in_snapshot(turn, through);
        if valid {
            assert(0 < turn <= through);
        }
    }

    fn lineage(agent: &str, stored: &str, turn: u64, index_turn: u64, facts_turn: u64, end: u64, through: u64, terminal: Option<u64>) {
        let wrong_facts = turn_index_matches("agt", "agt", 5, 5, 4, 7, 8, Some(7));
        assert(!wrong_facts); // checks indexed_turn_lineage_rule with segment_indexed_turn_client::lineage in segment_indexed_turn::retained_index_must_match_identity_and_both_turns
        let exact = turn_index_matches("agt", "agt", 5, 5, 5, 7, 8, Some(7));
        assert(exact);
        let valid = turn_index_matches(agent, stored, turn, index_turn, facts_turn, end, through, terminal);
        if valid {
            assert(agent@ == stored@ && turn == index_turn && turn == facts_turn && end <= through);
            assert(terminal.is_none() || terminal.unwrap() <= end);
        }
    }

    fn points(turn: u64, indexed_through: u64, snapshot_through: u64) {
        let next = point_request(5, 7, 9);
        assert(next.successor == Some(8u64)); // checks indexed_turn_points_rule with segment_indexed_turn_client::points in segment_indexed_turn::certified_evidence_precedes_bounded_source_points
        assert(next.start == 5);
        let exact = point_request(5, 7, 7);
        assert(exact.successor.is_none());
        let result = point_request(turn, indexed_through, snapshot_through);
        assert(result.start == turn);
        if let Some(value) = result.successor {
            assert(value <= snapshot_through && value as int == indexed_through as int + 1);
        }
    }

    fn source(expected: TurnStart<'_>, observed: Option<TurnStart<'_>>, following: FollowingPoint) {
        proof! { reveal_strlit("first"); reveal_strlit("later"); }
        let start = TurnStart { turn: 5, origin_key: None, model: Some("model"), appended_at: "first" };
        let drift = TurnStart { appended_at: "later", ..start };
        let foreign = source_matches(start, Some(drift), FollowingPoint::Absent);
        assert(!foreign); // checks indexed_turn_source_rule with segment_indexed_turn_client::source in segment_indexed_turn::following_turn_must_match_its_own_source_row
        let exact = source_matches(start, Some(start), FollowingPoint::Turn { row: 8, turn: 8 });
        assert(exact);
        let result = source_matches(expected, observed, following);
        if result {
            assert(observed.is_some());
            let first = observed.unwrap();
            assert(first.turn == expected.turn && first.appended_at@ == expected.appended_at@);
            assert(first.origin_key.is_some() == expected.origin_key.is_some());
            assert(first.model.is_some() == expected.model.is_some());
            if let FollowingPoint::Turn { row, turn } = following { assert(row == turn); }
        }
    }

    fn metadata(has_usage: bool, legacy: bool, usage: Option<u64>, terminal: Option<u64>, prewrite: Option<u64>) {
        let complete = output_metadata(true, false, Some(9), Some(11), Some(7));
        assert(complete.is_some() && complete.unwrap().terminal_sequence == Some(11u64)); // checks indexed_turn_output_rule with segment_indexed_turn_client::metadata in segment_indexed_turn::metadata_preserves_each_fact_and_refuses_unlocated_usage
        let missing = output_metadata(true, true, None, Some(11), Some(7));
        assert(missing.is_none());
        if let Some(result) = output_metadata(has_usage, legacy, usage, terminal, prewrite) {
            assert(has_usage == usage.is_some());
            assert(result.legacy_model_known == legacy && result.usage_sequence == usage);
            assert(result.terminal_sequence == terminal && result.prewrite_sequence == prewrite);
        }
    }

    fn validation(end: u64, sequence: u64, error: u16) {
        let refused = validate_turn_evidence(
            &7u64, &5u64,
            |_: &u64| -> (result: Result<(), u16>) ensures result == Err(9u16) { Err(9) },
            |_: &u64, _: &u64| -> (result: Result<(), u16>) requires false { Ok(()) },
        );
        assert(refused == Err(9)); // checks indexed_turn_validation_rule with segment_indexed_turn_client::validation in segment_indexed_turn::invalid_index_prevents_facts_validation
        let valid = validate_turn_evidence(
            &7u64, &5u64,
            |_: &u64| -> (result: Result<(), u16>) ensures result == Ok(()) { Ok(()) },
            |_: &u64, _: &u64| -> (result: Result<(), u16>) ensures result == Ok(()) { Ok(()) },
        );
        assert(valid == Ok(()));
        let facts = validate_turn_evidence(
            &end, &sequence,
            |_: &u64| -> (result: Result<(), u16>) ensures result == Ok(()) { Ok(()) },
            |limit: &u64, seq: &u64| -> (result: Result<(), u16>)
                ensures result == if *seq <= *limit { Ok(()) } else { Err(error) }
            { if *seq <= *limit { Ok(()) } else { Err(error) } },
        );
        assert(facts == if sequence <= end { Ok(()) } else { Err(error) });
    }

    fn record(stored: u64) {
        let refusal = || -> (error: u16) ensures error == 9 { 9 };
        let kept = required_turn_record(Some(stored), refusal);
        let missing = required_turn_record(None::<u64>, refusal);
        assert(kept == Ok::<u64, u16>(stored) && missing == Err::<u64, u16>(9)); // checks indexed_turn_record_rule with segment_indexed_turn_client::record in segment_indexed_turn::a_missing_turn_record_has_only_the_callers_refusal
    }

    /// The same index and facts have one verdict, the exact error included.
    proof fn a_turn_validation_has_one_answer<
        'a, I, F, E, IndexCheck: FnOnce(&'a I) -> Result<(), E>, FactsCheck: FnOnce(&'a I, &'a F) -> Result<(), E>,
    >(
        index: &'a I, facts: &'a F, validate_index: IndexCheck, validate_facts: FactsCheck,
        one: Result<(), E>, other: Result<(), E>,
    )
        requires
            turn_validation_answers_once(index, facts, validate_index, validate_facts),
            indexed_turn_validation_rule(index, facts, validate_index, validate_facts, one),
            indexed_turn_validation_rule(index, facts, validate_index, validate_facts, other),
        ensures
            one == other,
    {
    }

    /// The same record is kept, or its absence has one error.
    proof fn a_turn_record_has_one_answer<T, E, Refusal: FnOnce() -> E>(
        record: Option<T>, refusal: Refusal, one: Result<T, E>, other: Result<T, E>,
    )
        requires
            turn_refusal_answers_once(record, refusal),
            indexed_turn_record_rule(record, refusal, one),
            indexed_turn_record_rule(record, refusal, other),
        ensures
            one == other,
    {
    }
}
