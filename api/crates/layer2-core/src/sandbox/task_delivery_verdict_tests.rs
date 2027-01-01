use super::{has_pending_delivery, TaskAcceptanceReason, TaskAcceptanceVerdict};
use cma_documents::deliverable_receipt::may_record_delivery;
use cma_documents::deliverable_reference::DeliverableStatus;

#[test]
fn retained_task_verdict_authorizes_only_pending_required_work() {
    use TaskAcceptanceReason::*;
    use TaskAcceptanceVerdict::*;

    assert!(!has_pending_delivery(InProgress));
    assert!(!has_pending_delivery(Succeeded));
    for (reason, pending) in [
        (RequiredStepsIncomplete, true),
        (RequiredDeliverablesMissing, true),
        (Interrupted, false),
        (ExecutionFailed, false),
        (HistoryIncomplete, false),
    ] {
        let needs_attention = has_pending_delivery(NeedsAttention(reason));
        assert_eq!(needs_attention, pending);
        assert_eq!(
            may_record_delivery(3, 3, needs_attention, DeliverableStatus::Ready),
            pending
        );
        assert!(!has_pending_delivery(Indeterminate(reason)));
    }
}
