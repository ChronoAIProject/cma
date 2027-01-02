//! Readback decisions for numbered Agent control publication.

use crate::agent_log_segments::writer_commit::rules::stored_exactly;
use cma_kit_mongo::guarded::TransitionOutcome;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_history_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlHistoryObservation<'a, T> {
    Segmented(Option<bool>),
    Legacy {
        expected: Option<&'a T>,
        read: Option<Option<&'a T>>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlHistoryAction<'a, T> {
    ReadSegmented,
    ReadLegacy(&'a T),
    NextLegacy,
    Confirmed,
    Absent,
}

// Rule — Confirm a segmented publication or the whole exact legacy history. Stop on the first missing or changed entry.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        control_history_has_one_answer(observation, equal),
    ensures control_history_step_result(observation, equal, action),
))]
pub fn control_history_step<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observation: ControlHistoryObservation<'a, T>,
    equal: F,
) -> ControlHistoryAction<'a, T> {
    match observation {
        ControlHistoryObservation::Segmented(None) => ControlHistoryAction::ReadSegmented,
        ControlHistoryObservation::Segmented(Some(true))
        | ControlHistoryObservation::Legacy { expected: None, .. } => {
            ControlHistoryAction::Confirmed
        }
        ControlHistoryObservation::Segmented(Some(false)) => ControlHistoryAction::Absent,
        ControlHistoryObservation::Legacy {
            expected: Some(expected),
            read: None,
        } => ControlHistoryAction::ReadLegacy(expected),
        ControlHistoryObservation::Legacy {
            expected: Some(expected),
            read: Some(actual),
        } => {
            if stored_exactly(actual, expected, equal) {
                ControlHistoryAction::NextLegacy
            } else {
                ControlHistoryAction::Absent
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteCommitObservation<U, H, E, T> {
    Unchanged(U),
    Committed,
    Unknown {
        history: H,
        error: E,
        operation_time: Option<T>,
    },
    Readback(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteCommitAction<U, H, E, T> {
    Unchanged(U),
    Applied,
    ReadSnapshot { history: H, operation_time: T },
    MissingOperationTime(E),
    Unconfirmed,
}

// Rule — A lost Delete commit reply must read the original history at the actual operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures delete_commit_action_result(observation, action)))]
pub fn delete_commit_action<U, H, E, T>(
    observation: DeleteCommitObservation<U, H, E, T>,
) -> DeleteCommitAction<U, H, E, T> {
    match observation {
        DeleteCommitObservation::Unchanged(outcome) => DeleteCommitAction::Unchanged(outcome),
        DeleteCommitObservation::Committed | DeleteCommitObservation::Readback(true) => {
            DeleteCommitAction::Applied
        }
        DeleteCommitObservation::Readback(false) => DeleteCommitAction::Unconfirmed,
        DeleteCommitObservation::Unknown {
            history,
            error,
            operation_time,
        } => match operation_time {
            Some(operation_time) => DeleteCommitAction::ReadSnapshot {
                history,
                operation_time,
            },
            None => DeleteCommitAction::MissingOperationTime(error),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteWriteAction<H, E, D> {
    FenceEffect(H),
    Unchanged(TransitionOutcome),
    SequenceConflict,
    Domain(E),
    Driver(D),
}

// Rule — Fence the effect only after an applied write with exact history, preserve a rejection without history, and keep each error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures delete_write_action_result(observed, action)))]
pub fn delete_write_action<H, E, D>(
    observed: Result<(TransitionOutcome, Option<H>), DeleteWriteFailure<E, D>>,
) -> DeleteWriteAction<H, E, D> {
    match observed {
        Ok((TransitionOutcome::Applied, Some(history))) => DeleteWriteAction::FenceEffect(history),
        Ok((TransitionOutcome::Applied, None)) | Ok((_, Some(_))) => {
            DeleteWriteAction::SequenceConflict
        }
        Ok((outcome, None)) => DeleteWriteAction::Unchanged(outcome),
        Err(DeleteWriteFailure::Domain(error)) => DeleteWriteAction::Domain(error),
        Err(DeleteWriteFailure::Driver(error)) => DeleteWriteAction::Driver(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteWriteFailure<E, D> {
    Domain(E),
    Driver(D),
}
