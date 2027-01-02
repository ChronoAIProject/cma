verus! {

pub open spec fn create_rollback_completion_result<S, C>(
    observed: CreateRollbackObservation<S, C>, action: CreateRollbackAction<S, C>,
) -> bool {
    match observed {
        CreateRollbackObservation::Staged(Ok(result)) => {
            &&& (action is Commit <==> result is Applied)
            &&& (!(result is Applied) ==> action == CreateRollbackAction::Abort(Ok(result)))
        },
        CreateRollbackObservation::Staged(Err(error)) =>
            action == CreateRollbackAction::Abort(Err(error)),
        CreateRollbackObservation::Unknown(error) => {
            &&& action is ReadTerminal
            &&& (action matches CreateRollbackAction::ReadTerminal(original) ==> original == error)
        },
        CreateRollbackObservation::Failed(error) =>
            action == CreateRollbackAction::ReturnError(error),
        CreateRollbackObservation::Committed =>
            action matches CreateRollbackAction::Finish { result, wake_outbox }
                && result is Applied && wake_outbox,
        CreateRollbackObservation::Aborted(result) => action == CreateRollbackAction::Finish {
            result, wake_outbox: result is Replayed,
        },
        CreateRollbackObservation::Preflight(result) | CreateRollbackObservation::Readback(result) =>
            action == CreateRollbackAction::Finish {
                result, wake_outbox: result is Applied || result is Replayed,
            },
    }
}

}
