use cma_core_store::conversation_mutation_validation::rules::*;
use vstd::prelude::*;

verus! {
    fn counts(cursor: Cursor, events: Option<u64>) {
        let next = advance(Cursor { revision: 6, last: 11 }, Some(3));
        assert(next == Advance::Candidate(Cursor { revision: 7, last: 14 })); // checks mutation_advance_rule with conversation_mutation_validation_client::counts in conversation_mutation_validation::append_advances_exact_coordinates_and_preserves_overflow_precedence
        let both = advance(Cursor { revision: u64::MAX, last: u64::MAX }, Some(1));
        assert(both == Advance::RevisionConflict);
        if let Advance::Candidate(c) = advance(cursor, events) {
            assert(events.is_some() && c.revision as int == cursor.revision as int + 1);
            assert(c.last as int == cursor.last as int + events.unwrap() as int);
        }
    }

    fn texts(one: &str, other: &str)
        requires
            one@ != other@,
    {
        let absent = same_text(None, None);
        let equal = same_text(Some(one), Some(one));
        assert(absent && equal);
        let peer = same_text(None, Some(one));
        let different = same_text(Some(one), Some(other));
        assert(!peer && !different); // checks mutation_text_rule with conversation_mutation_validation_client::texts in conversation_mutation_validation::an_absent_text_equals_only_an_absent_text
    }

    fn coordinates(id: &str, other: &str)
        requires
            id@ != other@,
    {
        let current = Cursor { revision: 4, last: 6 };
        let next = Cursor { revision: 5, last: 8 };
        let exact = observed(Input { time_valid: true, generation: 7, events: 2 },
            Observed { cursor: current, actual_last: 6, live: true, conversation: Some(id) },
            Replacement { cursor: next, live: true, conversation: Some(id) }, current, next);
        assert(exact);
        let absent = observed(Input { time_valid: true, generation: 7, events: 2 },
            Observed { cursor: current, actual_last: 6, live: true, conversation: None },
            Replacement { cursor: next, live: true, conversation: Some(id) }, current, next);
        let foreign = observed(Input { time_valid: true, generation: 7, events: 2 },
            Observed { cursor: current, actual_last: 6, live: true, conversation: Some(other) },
            Replacement { cursor: next, live: true, conversation: Some(id) }, current, next);
        let empty = observed(Input { time_valid: true, generation: 7, events: 0 },
            Observed { cursor: current, actual_last: 6, live: true, conversation: Some(id) },
            Replacement { cursor: next, live: true, conversation: Some(id) }, current, next);
        assert(!absent && !foreign && !empty);
        let stale = observed(Input { time_valid: true, generation: 7, events: 2 },
            Observed { cursor: current, actual_last: 7, live: true, conversation: Some(id) },
            Replacement { cursor: next, live: true, conversation: Some(id) }, current, next);
        assert(!stale); // checks mutation_observation_rule with conversation_mutation_validation_client::coordinates in conversation_mutation_validation::append_needs_the_exact_live_conversation_observation
    }

    fn runtime(request: u64, present: Option<u64>, proposed: Option<u64>) {
        let stale = generation(5, Some(5), Some(6));
        assert(!stale); // checks mutation_generation_rule with conversation_mutation_validation_client::runtime in conversation_mutation_validation::both_heads_must_keep_the_requested_runtime_generation
        let exact = generation(5, Some(5), Some(5));
        assert(exact);
        if generation(request, present, proposed) {
            assert(present == Some(request) && proposed == Some(request));
        }
    }

    fn custody(saved: Lineage<'_>, owner: &str)
        requires
            owner@ != saved.owner@,
    {
        let exact = lineage(saved, saved);
        assert(exact);
        let foreign = Lineage { agent: saved.agent, worktree: saved.worktree, workspace: saved.workspace, sandbox: saved.sandbox, owner, creation_identity: saved.creation_identity, creation_fingerprint: saved.creation_fingerprint };
        let bad = lineage(saved, foreign);
        assert(!bad); // checks mutation_lineage_rule with conversation_mutation_validation_client::custody in conversation_mutation_validation::append_cannot_change_its_owner_or_ancestry
    }

    fn times(saved: History<'_>, at: &str)
        requires
            saved.deleted_at is None,
    {
        let exact = history(saved, saved);
        assert(exact);
        let deleted = History { title: saved.title, created_at: saved.created_at, ready_at: saved.ready_at, stopped_at: saved.stopped_at, deleted_at: Some(at) };
        let bad = history(saved, deleted);
        assert(!bad); // checks mutation_history_rule with conversation_mutation_validation_client::times in conversation_mutation_validation::append_cannot_change_the_title_or_a_time
    }

    fn work() {
        let equal = work_change(true, || -> (installs: bool) { true });
        assert(equal is Same);
        let install = work_change(false, || -> (installs: bool) ensures installs { true });
        let foreign = work_change(false, || -> (installs: bool) ensures !installs { false });
        assert(install is Install && foreign is Other); // checks mutation_work_rule with conversation_mutation_validation_client::work in conversation_mutation_validation::each_retained_value_is_compared
    }

    /// One comparison of different work fixes one classification.
    proof fn work_change_has_one_answer<F: FnOnce() -> bool>(
        same: bool, installs: F, left: WorkChange, right: WorkChange,
    )
        requires
            one_work_answer(same, installs),
            mutation_work_rule(same, installs, left),
            mutation_work_rule(same, installs, right),
        ensures left == right,
    {
    }

    fn order(check: MutationCheck) {
        let first = mutation_step(None);
        let second = mutation_step(Some((MutationCheck::Position, true)));
        let third = mutation_step(Some((MutationCheck::Generation, true)));
        let fourth = mutation_step(Some((MutationCheck::Retained, true)));
        let accepted = mutation_step(Some((MutationCheck::Shape, true)));
        assert(first == MutationStep::Check(MutationCheck::Position) && second == MutationStep::Check(MutationCheck::Generation));
        assert(third == MutationStep::Check(MutationCheck::Retained) && fourth == MutationStep::Check(MutationCheck::Shape));
        assert(accepted is Accept);
        let failed = mutation_step(Some((check, false)));
        assert(failed is Refuse); // checks mutation_step_rule with conversation_mutation_validation_client::order in conversation_mutation_validation::an_append_is_checked_in_one_order
    }

    fn values() {
        let same = RetainedValues { profile: true, capabilities: true, failure: true, requested_stop_reason: true, stop_reason: true, origin: true, work: WorkChange::Same };
        let kept = retained(true, true, same);
        let install = retained(true, true, RetainedValues { profile: true, capabilities: true, failure: true, requested_stop_reason: true, stop_reason: true, origin: true, work: WorkChange::Install });
        assert(kept && install);
        let foreign = retained(false, true, same);
        let profile = retained(true, true, RetainedValues { profile: false, capabilities: true, failure: true, requested_stop_reason: true, stop_reason: true, origin: true, work: WorkChange::Same });
        assert(!foreign && !profile);
        let work = retained(true, true, RetainedValues { profile: true, capabilities: true, failure: true, requested_stop_reason: true, stop_reason: true, origin: true, work: WorkChange::Other });
        assert(!work); // checks mutation_retained_rule with conversation_mutation_validation_client::values in conversation_mutation_validation::each_retained_value_is_compared
    }
}
