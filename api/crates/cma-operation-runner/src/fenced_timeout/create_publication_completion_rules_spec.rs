verus! {

pub open spec fn create_publication_completion_result<E>(
    observed: CreateCommitObservation<E>, prepared: bool, pinned: usize,
    action: CreateCommitAction<E>,
) -> bool {
    let committed = observed is Committed || observed is Readback;
    let contended = observed matches CreateCommitObservation::Retry { write_conflict, .. }
        && write_conflict;
    &&& (action is ClearAndFinish <==> committed)
    &&& (action is ReadTerminal <==> observed is Unknown)
    &&& (action is ClearAndConsiderRetry <==> contended)
    &&& (action matches CreateCommitAction::ReadTerminal(error) ==>
        observed == CreateCommitObservation::Unknown(error))
    &&& (action matches CreateCommitAction::ClearAndConsiderRetry(error) ==>
        (observed matches CreateCommitObservation::Retry { error: original, write_conflict }
            && original == error && write_conflict))
    &&& (action matches CreateCommitAction::ReturnError(error) ==>
        observed == CreateCommitObservation::Failed(error)
            || (observed matches CreateCommitObservation::Retry { error: original, write_conflict }
                && original == error && !write_conflict))
    &&& (action matches CreateCommitAction::ClearAndFinish { result, notice } ==> {
        let confirmed = result is Applied || result is Replayed;
        &&& (observed is Committed ==> result == Confirmed::Applied(()))
        &&& (observed is Readback ==> observed == CreateCommitObservation::Readback(result))
        &&& (notice is None <==> !confirmed)
        &&& (notice is SandboxAndAgents <==> confirmed && prepared)
        &&& (notice is Sandbox <==> confirmed && !prepared && pinned == 0)
    })
}

}
