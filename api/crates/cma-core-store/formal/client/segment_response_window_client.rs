use cma_core_store::segment_response_window::rules::{
    binding_matches, response_window_end, response_window_gate_rule, response_window_open, response_window_plan,
    response_window_witness, window_selection_answers_once, Lineage, WindowPlan, WindowWitness,
};
use vstd::prelude::*;

verus! {
    fn check_lineage(binding: &str, requested: Lineage, current: Lineage) {
        proof! { reveal_strlit("owner"); reveal_strlit("other"); }
        let original = Lineage {
            agent: "agt", created_at: "at", owner: "owner", workspace: "ws",
            sandbox: "sbx", worktree: "tree", creation_worktree: "original",
        };
        let foreign = Lineage {
            agent: "agt", created_at: "at", owner: "other", workspace: "ws",
            sandbox: "sbx", worktree: "tree", creation_worktree: "original",
        };
        let wrong_owner = binding_matches("agt", original, foreign);
        assert(!wrong_owner); // checks bound_response_lineage_rule with segment_response_window_client::check_lineage in segment_response_window::bound_window_requires_exact_incarnation_and_ownership
        let exact = binding_matches("agt", original, original);
        assert(exact);
        if binding_matches(binding, requested, current) {
            assert(binding@ == requested.agent@ && current.agent@ == requested.agent@);
            assert(current.owner@ == requested.owner@ && current.created_at@ == requested.created_at@);
            assert(current.creation_worktree@ == requested.creation_worktree@);
        }
    }

    fn check_range(verified_prefix: bool, turn: Option<u64>, head: u64, distance: u64) {
        let first = response_window_plan(true, Some(1), 20, 4);
        assert(first == (WindowPlan::Read { turn: 1, after: 0, limit: 5 })); // checks response_window_plan_rule with segment_response_window_client::check_range in segment_response_window::window_plan_bounds_lookups_and_prioritizes_untrusted_history
        let exact = response_window_plan(true, Some(5), 20, 4);
        assert(exact == (WindowPlan::Read { turn: 5, after: 4, limit: 9 }));
        if let WindowPlan::Read { turn: selected, after, limit } = response_window_plan(verified_prefix, turn, head, distance) {
            assert(verified_prefix && turn == Some(selected) && after as int + 1 == selected as int);
            assert(selected <= limit <= head && limit as int <= selected as int + distance as int);
        }
    }

    fn check_end(next: Option<u64>, limit: u64, head: u64) {
        let partial = response_window_end(None, 9, 10);
        assert(partial.is_none()); // checks response_window_end_rule with segment_response_window_client::check_end in segment_response_window::a_missing_next_turn_requires_reading_through_the_head
        let complete = response_window_end(None, 10, 10);
        assert(complete == Some(10u64));
        let found = response_window_end(Some(8), 9, 10);
        assert(found == Some(8u64));
        let observed = response_window_end(next, limit, head);
        assert(next.is_some() ==> observed == next);
        assert(next.is_none() && observed.is_some() ==> limit == head && observed == Some(head));
    }

    fn check_witness(turn: u64, first: Option<u64>, next: Option<u64>, last: Option<u64>) {
        let missing = response_window_witness(5, Some(5), Some(7), None);
        assert(missing == WindowWitness::Conflict); // checks response_window_witness_rule with segment_response_window_client::check_witness in segment_response_window::model_fallback_precedes_next_turn_verification
        let complete = response_window_witness(5, Some(5), Some(7), Some(7));
        assert(complete == WindowWitness::Verified);
        if matches!(response_window_witness(turn, first, next, last), WindowWitness::Verified) {
            assert(first == Some(turn) && (next.is_none() || next == last));
        }
    }

    fn check_gate() {
        let open = response_window_open(true, || -> (selected: bool) ensures selected { true });
        assert(open); // checks response_window_gate_rule with segment_response_window_client::check_gate in segment_response_window::a_window_needs_the_reader_and_the_selected_agent
        let unselected = response_window_open(true, || -> (selected: bool) ensures !selected { false });
        let off = response_window_open(false, || -> (selected: bool) ensures selected { true });
        assert(!unselected && !off);
    }

    /// The same Agent and reader have one answer.
    proof fn a_window_gate_has_one_answer<F: FnOnce() -> bool>(bounded: bool, selected: F, one: bool, other: bool)
        requires
            window_selection_answers_once(bounded, selected),
            response_window_gate_rule(bounded, selected, one),
            response_window_gate_rule(bounded, selected, other),
        ensures
            one == other,
    {
    }
}
