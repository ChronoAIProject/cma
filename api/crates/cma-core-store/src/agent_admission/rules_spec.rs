verus! {

pub open spec fn admission_workspace_rule(number: u64, revision: u64, result: Option<(u64, u64)>) -> bool {
    match result {
        Some(next) => next.0 == number + 1 && next.1 == revision + 1,
        None => number == u64::MAX || revision == u64::MAX,
    }
}

pub open spec fn admission_insert_rule(target: InsertTarget, unresolved: bool, duplicate: bool, result: InsertRefusal) -> bool {
    match result {
        InsertRefusal::Duplicate => duplicate && target is Aggregate,
        InsertRefusal::AgentDuplicate => duplicate && target is Agent,
        InsertRefusal::SequenceConflict => duplicate && target is Log && !unresolved,
        InsertRefusal::Driver => !duplicate || (target is Log && unresolved),
    }
}

#[verifier::prophetic]
pub open spec fn exact_artifact_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    actual: Option<&'a T>, expected: &'a T, equal: F, result: Result<bool, OtherArtifact>,
) -> bool {
    match actual {
        None => result == Ok::<bool, OtherArtifact>(false),
        Some(stored) => {
            &&& result == Ok::<bool, OtherArtifact>(true) || result is Err
            &&& equal.ensures((stored, expected), result is Ok)
        },
    }
}

pub open spec fn same_first_input(requested: FirstInput<'_>, retained: FirstInput<'_>) -> bool {
    requested.purpose == retained.purpose && requested.payload@ == retained.payload@
}

pub open spec fn admission_replay_input_rule(input: ReplayInput<'_>, result: bool) -> bool {
    result == match input.recorded {
        Some(equal) => equal,
        None => input.requested matches Some(requested) ==> (input.retained matches Some(retained) && same_first_input(requested, retained)),
    }
}

pub open spec fn session_snapshot_rule(time: Option<(u32, u32)>, result: bool) -> bool {
    result == (time is Some)
}

} // verus!
