use crate::agent_log_segments::writer_commit::rules::publication_exact_value_rule;
use crate::rules::single_answer;

verus! {

#[verifier::prophetic]
pub open spec fn control_history_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observation: ControlHistoryObservation<'a, T>, equal: F,
) -> bool {
    observation matches ControlHistoryObservation::Legacy {
        expected: Some(expected), read: Some(Some(actual)),
    } ==> single_answer(equal, (actual, expected))
}

#[verifier::prophetic]
pub open spec fn control_history_step_result<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observation: ControlHistoryObservation<'a, T>, equal: F, action: ControlHistoryAction<'a, T>,
) -> bool {
    match observation {
        ControlHistoryObservation::Segmented(observed) => {
            &&& (action is ReadSegmented <==> observed is None)
            &&& (action is Confirmed <==> (observed matches Some(matched) && matched))
            &&& (action is Absent <==> (observed matches Some(matched) && !matched))
        },
        ControlHistoryObservation::Legacy { expected, read } => {
            match expected {
                None => action is Confirmed,
                Some(expected) => match read {
                    None => action matches ControlHistoryAction::ReadLegacy(entry) && entry == expected,
                    Some(actual) => {
                        &&& (action is NextLegacy || action is Absent)
                        &&& publication_exact_value_rule(actual, expected, equal, action is NextLegacy)
                    },
                },
            }
        },
    }
}

pub open spec fn delete_commit_action_result<U, H, E, T>(
    observation: DeleteCommitObservation<U, H, E, T>, action: DeleteCommitAction<U, H, E, T>,
) -> bool {
    match action {
        DeleteCommitAction::Unchanged(outcome) =>
            observation matches DeleteCommitObservation::Unchanged(observed) && outcome == observed,
        DeleteCommitAction::Applied => observation is Committed
            || (observation matches DeleteCommitObservation::Readback(confirmed) && confirmed),
        DeleteCommitAction::ReadSnapshot { history, operation_time } => observation matches
            DeleteCommitObservation::Unknown { history: stored, error: _, operation_time: Some(time) }
                && history == stored && operation_time == time,
        DeleteCommitAction::MissingOperationTime(error) => observation matches
            DeleteCommitObservation::Unknown { history: _, error: original, operation_time: None }
                && error == original,
        DeleteCommitAction::Unconfirmed =>
            observation matches DeleteCommitObservation::Readback(confirmed) && !confirmed,
    }
}

pub open spec fn delete_write_action_result<H, E, D>(
    observed: Result<(TransitionOutcome, Option<H>), DeleteWriteFailure<E, D>>,
    action: DeleteWriteAction<H, E, D>,
) -> bool {
    match action {
        DeleteWriteAction::FenceEffect(history) =>
            observed matches Ok((TransitionOutcome::Applied, Some(recorded))) && history == recorded,
        DeleteWriteAction::Unchanged(outcome) =>
            observed matches Ok((reported, None)) && !(reported is Applied) && outcome == reported,
        DeleteWriteAction::SequenceConflict =>
            observed matches Ok((TransitionOutcome::Applied, None))
                || (observed matches Ok((reported, Some(_))) && !(reported is Applied)),
        DeleteWriteAction::Domain(error) =>
            observed matches Err(DeleteWriteFailure::Domain(original)) && error == original,
        DeleteWriteAction::Driver(error) =>
            observed matches Err(DeleteWriteFailure::Driver(original)) && error == original,
    }
}

}
