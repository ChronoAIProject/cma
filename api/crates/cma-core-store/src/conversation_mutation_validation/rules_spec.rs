verus! {
    pub open spec fn mutation_advance_rule(expected: Cursor, events: Option<u64>, result: Advance) -> bool {
        let revision_exists = expected.revision < u64::MAX;
        let all_events_fit = events.is_some() && expected.last as int + events.unwrap() as int <= u64::MAX as int;
        match result {
            Advance::RevisionConflict => events.is_some() && !revision_exists,
            Advance::SequenceConflict => events.is_none() || (revision_exists && !all_events_fit),
            Advance::Candidate(next) => events.is_some()
                && next.revision as int == expected.revision as int + 1
                && next.last as int == expected.last as int + events.unwrap() as int,
        }
    }

    pub open spec fn mutation_observation_rule(
        input: Input, current: Observed, replacement: Replacement, expected: Cursor, candidate: Cursor, result: bool,
    ) -> bool {
        let comparable = (input.time_valid, input.events_present, input.same_conversation, current.live, replacement.live)
            == (true, true, true, true, true) && input.generation > 0;
        result == (comparable && (current.cursor, current.actual_last, replacement.cursor) == (expected, expected.last, candidate))
    }

    pub open spec fn mutation_generation_rule(request: u64, current: Option<u64>, replacement: Option<u64>, result: bool) -> bool {
        result == ((current, replacement) == (Some(request), Some(request)))
    }

    pub open spec fn lineage_key(value: Lineage) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>) {
        (value.agent@, value.owner@, value.sandbox@, value.workspace@, value.worktree@,
         value.creation_identity@, value.creation_fingerprint@)
    }

    pub open spec fn mutation_lineage_rule(current: CurrentLineage, replacement: ReplacementLineage, result: bool) -> bool {
        result == (lineage_key(current.0) == lineage_key(replacement.0))
    }
}
