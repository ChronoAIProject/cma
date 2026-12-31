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

pub open spec fn optional_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        None => None,
        Some(text) => Some(text@),
    }
}

pub open spec fn mutation_text_rule(current: Option<&str>, next: Option<&str>, same: bool) -> bool {
    same == (optional_text(current) == optional_text(next))
}

pub open spec fn mutation_observation_rule(
    input: Input, current: Observed<'_>, next: Replacement<'_>, expected: Cursor, candidate: Cursor, result: bool,
) -> bool {
    result == {
        &&& input.time_valid && input.generation > 0
        &&& input.events > 0
        &&& current.live && next.live
        &&& current.cursor == expected
        &&& current.actual_last == expected.last
        &&& next.cursor == candidate
        &&& optional_text(current.conversation) == optional_text(next.conversation)
    }
}

pub open spec fn mutation_generation_rule(request: u64, current: Option<u64>, next: Option<u64>, result: bool) -> bool {
    result == ((current, next) == (Some(request), Some(request)))
}

pub open spec fn lineage_key(value: Lineage<'_>) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>) {
    (value.agent@, value.owner@, value.sandbox@, value.workspace@, value.worktree@,
     value.creation_identity@, value.creation_fingerprint@)
}

pub open spec fn mutation_lineage_rule(current: Lineage<'_>, next: Lineage<'_>, result: bool) -> bool {
    result == (lineage_key(current) == lineage_key(next))
}

pub open spec fn history_key(value: History<'_>) -> (Option<Seq<char>>, Seq<char>, Option<Seq<char>>, Option<Seq<char>>, Option<Seq<char>>) {
    (optional_text(value.title), value.created_at@, optional_text(value.ready_at),
     optional_text(value.stopped_at), optional_text(value.deleted_at))
}

pub open spec fn mutation_history_rule(current: History<'_>, next: History<'_>, result: bool) -> bool {
    result == (history_key(current) == history_key(next))
}

pub open spec fn mutation_retained_rule(lineage: bool, history: bool, values: RetainedValues, result: bool) -> bool {
    result == {
        &&& lineage && history
        &&& values.profile && values.capabilities && values.failure
        &&& values.requested_stop_reason && values.stop_reason
        &&& values.origin
        &&& !(values.work is Other)
    }
}

}
