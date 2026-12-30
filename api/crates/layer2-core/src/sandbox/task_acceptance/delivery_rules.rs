//! Admission and replay for a verified task deliverable receipt.

use cma_documents::{
    deliverable_reference::DeliverableStatus, deliverable_status::may_confirm_deliverable,
};

/// A verified reference can advance a pending task only in its own turn.
pub fn may_record_delivery(
    task_turn: u64,
    reading_turn: u64,
    pending_deliverables: bool,
    status: DeliverableStatus,
) -> bool {
    task_turn == reading_turn && pending_deliverables && may_confirm_deliverable(status)
}

/// The receipt must bind the exact answer and delivery identities.
pub fn deliverable_receipt_matches(
    retained_answer: &str,
    retained_delivery: &str,
    requested_answer: &str,
    requested_delivery: &str,
) -> bool {
    retained_answer == requested_answer && retained_delivery == requested_delivery
}
