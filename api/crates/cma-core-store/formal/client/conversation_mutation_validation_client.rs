use cma_core_store::conversation_mutation_validation::rules::*;
use vstd::prelude::*;

verus! {
    fn counts(cursor: Cursor, events: Option<u64>) {
        let next = advance(Cursor {revision: 6, last: 11}, Some(3));
        assert(next == Advance::Candidate(Cursor {revision: 7, last: 14})); // checks mutation_advance_rule with conversation_mutation_validation_client::counts in conversation_mutation_validation::append_advances_exact_coordinates_and_preserves_overflow_precedence
        let both = advance(Cursor {revision: u64::MAX, last: u64::MAX}, Some(1));
        assert(both == Advance::RevisionConflict);
        if let Advance::Candidate(c) = advance(cursor, events) {
            assert(events.is_some() && c.revision as int == cursor.revision as int + 1);
            assert(c.last as int == cursor.last as int + events.unwrap() as int);
        }
    }

    fn coordinates(input: Input, stored: Observed, replacement: Replacement, expected: Cursor, candidate: Cursor) {
        let current = Cursor {revision: 4, last: 6};
        let next = Cursor {revision: 5, last: 8};
        let result = observed(Input {time_valid: true, generation: 7, events_present: true, same_conversation: true},
            Observed {cursor: current, actual_last: 7, live: true}, Replacement {cursor: next, live: true}, current, next);
        assert(!result); // checks mutation_observation_rule with conversation_mutation_validation_client::coordinates in conversation_mutation_validation::append_needs_the_exact_live_conversation_observation
        let exact = observed(Input {time_valid: true, generation: 7, events_present: true, same_conversation: true},
            Observed {cursor: current, actual_last: 6, live: true}, Replacement {cursor: next, live: true}, current, next);
        assert(exact);
        let actual = stored.actual_last;
        if observed(input, stored, replacement, expected, candidate) { assert(actual == expected.last); }
    }

    fn runtime(request: u64, present: Option<u64>, proposed: Option<u64>) {
        let stale = generation(5, Some(5), Some(6));
        assert(!stale); // checks mutation_generation_rule with conversation_mutation_validation_client::runtime in conversation_mutation_validation::both_heads_must_keep_the_requested_runtime_generation
        let exact = generation(5, Some(5), Some(5));
        assert(exact);
        if generation(request, present, proposed) { assert(present == Some(request) && proposed == Some(request)); }
    }

    fn custody(current: CurrentLineage, replacement: ReplacementLineage) {
        proof! { reveal_strlit("owner"); reveal_strlit("foreign"); }
        let saved = Lineage {agent: "agt", worktree: "tree", workspace: "space", sandbox: "box", owner: "owner", creation_identity: "key", creation_fingerprint: "creation"};
        let foreign = Lineage {agent: "agt", worktree: "tree", workspace: "space", sandbox: "box", owner: "foreign", creation_identity: "key", creation_fingerprint: "creation"};
        let bad = lineage(CurrentLineage(saved), ReplacementLineage(foreign));
        assert(!bad); // checks mutation_lineage_rule with conversation_mutation_validation_client::custody in conversation_mutation_validation::append_cannot_change_its_owner_or_ancestry
        let exact = lineage(CurrentLineage(saved), ReplacementLineage(saved));
        assert(exact);
        let a = current.0;
        let b = replacement.0;
        if lineage(current, replacement) { assert(a.owner@ == b.owner@ && a.workspace@ == b.workspace@ && a.sandbox@ == b.sandbox@); }
    }
}
