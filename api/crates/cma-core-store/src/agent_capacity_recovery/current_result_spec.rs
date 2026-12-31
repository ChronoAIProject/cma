verus! {

pub open spec fn current_result_action_rule(
    retained: ResultPosition,
    current: ResultPosition,
    phase: ResultPhase,
    result: CurrentResultAction,
) -> bool {
    let same = (retained.revision, retained.sequence) == (current.revision, current.sequence);
    let later = phase is Completed && !same
        && current.revision >= retained.revision && current.sequence >= retained.sequence;
    match result {
        CurrentResultAction::CheckRetainedAgent => same,
        CurrentResultAction::ReadCurrentPublication => later,
        CurrentResultAction::Refuse => !(same || later),
    }
}

pub open spec fn current_result_publication_rule(
    current: ResultPosition, revision: i64, sequence: i64, result: bool,
) -> bool {
    result == ((revision as int, sequence as int) == (current.revision as int, current.sequence as int))
}

}
