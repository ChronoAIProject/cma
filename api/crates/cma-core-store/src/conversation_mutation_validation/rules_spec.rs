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

/// Different work is compared once, and the comparison has exactly one answer.
#[verifier::prophetic]
pub open spec fn mutation_work_one_answer<F: FnOnce() -> bool>(same: bool, installs: F) -> bool {
    !same ==> installs.requires(()) && (installs.ensures((), true) != installs.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn mutation_work_rule<F: FnOnce() -> bool>(same: bool, installs: F, change: WorkChange) -> bool {
    match change {
        WorkChange::Same => same,
        WorkChange::Install => !same && installs.ensures((), true),
        WorkChange::Other => !same && installs.ensures((), false),
    }
}

pub open spec fn mutation_check_rank(check: MutationCheck) -> int {
    match check {
        MutationCheck::Position => 0,
        MutationCheck::Generation => 1,
        MutationCheck::Retained => 2,
        MutationCheck::Shape => 3,
    }
}

pub open spec fn mutation_step_rule(last: Option<(MutationCheck, bool)>, step: MutationStep) -> bool {
    let passed = match last {
        None => 0,
        Some((check, _)) => mutation_check_rank(check) + 1,
    };
    match step {
        MutationStep::Refuse => last is Some && !(last->0).1,
        MutationStep::Accept => last is Some && (last->0).1 && passed == 4,
        MutationStep::Check(next) => (last is Some ==> (last->0).1) && mutation_check_rank(next) == passed,
    }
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
