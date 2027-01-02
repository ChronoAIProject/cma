verus! {

pub open spec fn create_publication_precommit_result<E>(
    observed: CreatePrecommitObservation<E>, action: CreatePrecommitAction<E>,
) -> bool {
    match observed {
        CreatePrecommitObservation::StartFailed { error, aborted } => {
            &&& (aborted ==> action == CreatePrecommitAction::ClearAndConsiderRetry(error))
            &&& (!aborted ==> action == CreatePrecommitAction::ReturnError(error))
        },
        CreatePrecommitObservation::Staged(Ok(result)) => {
            &&& (action is Commit <==> result is Applied)
            &&& (!(result is Applied) ==>
                action == CreatePrecommitAction::Abort(CreateStagingRefusal::Terminal(result)))
        },
        CreatePrecommitObservation::Staged(Err(refusal)) =>
            action == CreatePrecommitAction::Abort(refusal),
        CreatePrecommitObservation::Aborted { refusal, confirmed } => {
            match refusal {
                CreateStagingRefusal::Roster(error) => {
                    &&& (confirmed ==> action == CreatePrecommitAction::ClearAndReportRoster(error))
                    &&& (!confirmed ==> action is UnconfirmedRosterAbort)
                },
                CreateStagingRefusal::WriteConflict(error) => {
                    &&& (confirmed ==> action == CreatePrecommitAction::ClearAndConsiderRetry(error))
                    &&& (!confirmed ==> action == CreatePrecommitAction::ReturnError(error))
                },
                CreateStagingRefusal::OtherError(error) => {
                    &&& (confirmed ==> action == CreatePrecommitAction::ClearAndReturn(Err(error)))
                    &&& (!confirmed ==> action is UnconfirmedAbort)
                },
                CreateStagingRefusal::Terminal(result) => {
                    &&& (confirmed ==> action == CreatePrecommitAction::ClearAndReturn(Ok(result)))
                    &&& (!confirmed ==> action is UnconfirmedAbort)
                },
            }
        },
    }
}

}
