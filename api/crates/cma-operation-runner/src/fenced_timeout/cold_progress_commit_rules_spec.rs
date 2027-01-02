verus! {

pub open spec fn cold_progress_commit_result<S, D, E>(
    attempt: usize, limit: usize, observed: ColdProgressObservation<S, D, E>,
    action: ColdProgressAction<S, D, E>,
) -> bool {
    let room = attempt as int + 1 < limit as int;
    match observed {
        ColdProgressObservation::StartFailed { error, transient } => {
            &&& (action is Retry <==> (room && transient))
            &&& (!(room && transient) ==> action == ColdProgressAction::DriverError(error))
        },
        ColdProgressObservation::Applied => action is Commit,
        ColdProgressObservation::Refused(outcome) => action == ColdProgressAction::AbortRefusal(Ok(outcome)),
        ColdProgressObservation::DriverFailed { error, transient } => {
            &&& (action is AbortThenRetry <==> (room && transient))
            &&& (!(room && transient) ==> action == ColdProgressAction::AbortThenReturn(error))
        },
        ColdProgressObservation::DomainFailed(error) => action == ColdProgressAction::AbortRefusal(Err(error)),
        ColdProgressObservation::Commit(reply) => {
            &&& (action is Applied <==> (reply is Committed))
            &&& (action is Retry <==> ((reply is Retry) && room))
            &&& (action is CommitUnresolved <==> ((reply is Unresolved) || ((reply is Retry) && !room)))
        },
    }
}

}
