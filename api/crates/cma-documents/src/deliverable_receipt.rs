//! Admission and replay for a verified task deliverable receipt.

use crate::{
    deliverable_reference::DeliverableStatus, deliverable_status::may_confirm_deliverable,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_receipt_spec.rs");

/// The observed result of the guarded Agent revision save.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverableTaskSave {
    Saved,
    Conflict,
    NotFound,
    Unavailable,
}

/// Result of dispatch, with the successful readback and the conflict retry distinct.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverableTaskSaveAction {
    ReadBack,
    Retry,
    Exhausted,
    NotFound,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const DELIVERABLE_TASK_ATTEMPTS: u8 = 3;

/// Only a conflict on either of the first two saves retries.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures deliverable_task_save_action_result(attempt, observed, result)
))]
pub fn deliverable_task_save_action(
    attempt: u8,
    observed: DeliverableTaskSave,
) -> DeliverableTaskSaveAction {
    use DeliverableTaskSaveAction as Action;
    match observed {
        DeliverableTaskSave::Saved => Action::ReadBack,
        DeliverableTaskSave::Conflict if attempt < DELIVERABLE_TASK_ATTEMPTS => Action::Retry,
        DeliverableTaskSave::Conflict => Action::Exhausted,
        DeliverableTaskSave::NotFound => Action::NotFound,
        DeliverableTaskSave::Unavailable => Action::Unavailable,
    }
}

/// A verified reference can advance a pending task only in its own turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_record_delivery_result(task_turn, reading_turn, pending_deliverables, status, result)))]
pub fn may_record_delivery(
    task_turn: u64,
    reading_turn: u64,
    pending_deliverables: bool,
    status: DeliverableStatus,
) -> bool {
    task_turn == reading_turn && pending_deliverables && may_confirm_deliverable(status)
}

/// The receipt must bind the exact answer and delivery identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_receipt_matches_result(retained_answer, retained_delivery, requested_answer, requested_delivery, result)))]
pub fn deliverable_receipt_matches(
    retained_answer: &str,
    retained_delivery: &str,
    requested_answer: &str,
    requested_delivery: &str,
) -> bool {
    retained_answer == requested_answer && retained_delivery == requested_delivery
}

/// Rule — Only the exact task and final-answer turn may receive a confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_task_identity_result(stored_id, stored_turn, requested_id, answer_turn, result)))]
pub fn deliverable_task_identity(
    stored_id: &str,
    stored_turn: u64,
    requested_id: &str,
    answer_turn: u64,
) -> bool {
    stored_id == requested_id && stored_turn == answer_turn
}

/// Rule — A new task receipt advances the originating Agent revision by one when representable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_task_revision_result(revision, result)))]
pub fn deliverable_task_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}
