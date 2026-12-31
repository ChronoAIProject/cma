use cma_conversation_domain::queued_dispatch_recovery::{
    queued_dispatch_recovery, DispatchOperation, QueuedDispatch, QueuedDispatchRecovery,
};

verus! {

pub fn check_queued_dispatch_recovery() {
    let message = QueuedDispatch { first_unsettled: true, fenced: true, payload_sha256: "p", fenced_at: Some("t") };
    let operation = DispatchOperation { fenced: true, in_active_turn: true, payload_sha256: Some("p"), fenced_at: "t", fenced_seconds: Some(30) };
    let undated = DispatchOperation { fenced: true, in_active_turn: true, payload_sha256: Some("p"), fenced_at: "t", fenced_seconds: None };
    let later = QueuedDispatch { first_unsettled: false, fenced: true, payload_sha256: "p", fenced_at: Some("t") };
    let stale = queued_dispatch_recovery(true, Some(message), Some(operation), Some(930), 900);
    let early = queued_dispatch_recovery(true, Some(message), Some(operation), Some(929), 900);
    let behind = queued_dispatch_recovery(true, Some(later), Some(operation), Some(930), 900);
    let absent = queued_dispatch_recovery(true, None, Some(operation), Some(930), 900);
    let unread = queued_dispatch_recovery(true, Some(message), Some(undated), Some(930), 900);
    let unobserved = queued_dispatch_recovery(true, Some(message), Some(operation), None, 900);
    let ghost refused = early is Conflict && behind is Conflict && absent is Absent && unread is InvalidFence && unobserved is InvalidObservation;
    assert(stale is Recover && refused); // checks queued_dispatch_recovery_rule with check_queued_dispatch_recovery in queued_dispatch::recovery_needs_the_stale_dispatch_of_this_message
}

}
