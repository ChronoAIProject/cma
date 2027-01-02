use cma_core_store::operation_rules::control_history_rules::*;
use cma_kit_mongo::guarded::TransitionOutcome::{Applied, StaleFence, Superseded};
use vstd::prelude::*;

verus! {

fn history_confirms_only_the_original_entries() {
    let expected = 4u64;
    let wrong = 5u64;
    let equal = |actual: &u64, original: &u64| -> (same: bool)
        ensures same == (*actual == *original) { *actual == *original };
    let segmented_missing = control_history_step(ControlHistoryObservation::Segmented(Some(false)), equal);
    let segmented_exact = control_history_step(ControlHistoryObservation::Segmented(Some(true)), equal);
    let request = control_history_step(ControlHistoryObservation::Legacy {
        expected: Some(&expected), read: None,
    }, equal);
    let exact = control_history_step(ControlHistoryObservation::Legacy {
        expected: Some(&expected), read: Some(Some(&expected)),
    }, equal);
    let foreign = control_history_step(ControlHistoryObservation::Legacy {
        expected: Some(&expected), read: Some(Some(&wrong)),
    }, equal);
    let missing = control_history_step(ControlHistoryObservation::Legacy {
        expected: Some(&expected), read: Some(None),
    }, equal);
    let complete = control_history_step(ControlHistoryObservation::Legacy {
        expected: None, read: None,
    }, equal);
    assert(request matches ControlHistoryAction::ReadLegacy(entry) && entry == &expected);
    assert(exact is NextLegacy && foreign is Absent && missing is Absent && complete is Confirmed);
    assert(segmented_missing is Absent && segmented_exact is Confirmed); // checks control_history_step_result with control_history_client::history_confirms_only_the_original_entries in control_history::requires_each_exact_decoded_log_and_segmented_confirmation
}

proof fn control_history_step_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observation: ControlHistoryObservation<'a, T>, equal: F,
    first: ControlHistoryAction<'a, T>, other: ControlHistoryAction<'a, T>,
)
    requires
        control_history_has_one_answer(observation, equal),
        control_history_step_result(observation, equal, first),
        control_history_step_result(observation, equal, other),
    ensures first == other,
{
    if let ControlHistoryObservation::Legacy { expected: Some(expected), read: Some(Some(actual)) } = observation {
        assert(equal.ensures((actual, expected), first is NextLegacy));
        assert(equal.ensures((actual, expected), other is NextLegacy));
    }
}

fn unknown_commit_requires_its_original_readback_coordinate() {
    let unknown = delete_commit_action::<u8, u8, u8, u64>(
        DeleteCommitObservation::Unknown { history: 6, error: 9, operation_time: Some(19) },
    );
    let missing = delete_commit_action::<u8, u8, u8, u64>(
        DeleteCommitObservation::Unknown { history: 6, error: 9, operation_time: None },
    );
    let failed = delete_commit_action::<u8, u8, u8, u64>(DeleteCommitObservation::Readback(false));
    let applied = delete_commit_action::<u8, u8, u8, u64>(DeleteCommitObservation::Committed);
    let unchanged = delete_commit_action::<u8, u8, u8, u64>(DeleteCommitObservation::Unchanged(4));
    assert(missing == DeleteCommitAction::MissingOperationTime(9) && failed is Unconfirmed && applied is Applied && unchanged == DeleteCommitAction::Unchanged(4));
    assert(unknown == (DeleteCommitAction::ReadSnapshot { history: 6, operation_time: 19 })); // checks delete_commit_action_result with control_history_client::unknown_commit_requires_its_original_readback_coordinate in control_history::unknown_delete_commit_requires_its_exact_history_and_timestamp
}

fn delete_write_requires_the_applied_history() {
    let applied = delete_write_action::<u8, u8, u8>(Ok((Applied, Some(9))));
    let missing = delete_write_action::<u8, u8, u8>(Ok((Applied, None)));
    let stale = delete_write_action::<u8, u8, u8>(Ok((StaleFence, None)));
    let superseded = delete_write_action::<u8, u8, u8>(Ok((Superseded, None)));
    let inconsistent = delete_write_action::<u8, u8, u8>(Ok((StaleFence, Some(9))));
    let domain = delete_write_action::<u8, u8, u8>(Err(DeleteWriteFailure::Domain(6)));
    let driver = delete_write_action::<u8, u8, u8>(Err(DeleteWriteFailure::Driver(7)));
    assert(missing is SequenceConflict && inconsistent is SequenceConflict);
    assert(stale == DeleteWriteAction::Unchanged(StaleFence));
    assert(superseded == DeleteWriteAction::Unchanged(Superseded));
    assert(domain == DeleteWriteAction::Domain(6) && driver == DeleteWriteAction::Driver(7));
    assert(applied == DeleteWriteAction::FenceEffect(9)); // checks delete_write_action_result with control_history_client::delete_write_requires_the_applied_history in control_history::only_fences_applied_delete_with_exact_history
}

}
