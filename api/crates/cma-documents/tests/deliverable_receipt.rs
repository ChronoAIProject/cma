use cma_documents::{
    deliverable_receipt::{deliverable_receipt_matches, may_record_delivery},
    deliverable_reference::DeliverableStatus,
};

#[test]
fn receipts_require_pending_task_and_same_turn() {
    use DeliverableStatus::*;
    assert!(may_record_delivery(4, 4, true, Ready));
    assert!(may_record_delivery(4, 4, true, VersionChanged));
    assert!(!may_record_delivery(4, 4, false, Ready));
    assert!(!may_record_delivery(4, 5, true, Ready));
    assert!(!may_record_delivery(4, 4, true, Unchecked));
}

#[test]
fn receipts_bind_both_original_ids() {
    let matches =
        |answer, delivery| deliverable_receipt_matches("event:6", "delivery_a", answer, delivery);
    assert!(matches("event:6", "delivery_a"));
    assert!(!matches("event:7", "delivery_a"));
    assert!(!matches("event:6", "delivery_b"));
}
