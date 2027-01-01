use cma_conversation_service::reconcile_wake_policy::{reconcile_wake_owner, ReconcileOwner};

#[test]
fn reconcile_routes_only_to_the_current_local_or_exact_queued_owner() {
    assert_eq!(reconcile_wake_owner("local", "local", "local"), ReconcileOwner::Local);
    assert_eq!(reconcile_wake_owner("local", "local", "peer"), ReconcileOwner::Local);
    assert_eq!(reconcile_wake_owner("peer", "local", "peer"), ReconcileOwner::QueuedPeer);
    assert_eq!(reconcile_wake_owner("new", "local", "peer"), ReconcileOwner::Changed);
    assert_eq!(reconcile_wake_owner("PEER", "local", "peer"), ReconcileOwner::Changed);
}

#[test]
fn reconcile_queue_preserves_duplicate_precedence_and_exact_caps() {
    use cma_conversation_service::reconcile_wake_policy::{reconcile_admission, ReconcileAdmission};
    assert_eq!(reconcile_admission(true, true, 128, 384, 128, 512), ReconcileAdmission::Coalesced);
    assert_eq!(reconcile_admission(false, true, 128, 384, 128, 512), ReconcileAdmission::RateLimited);
    assert_eq!(reconcile_admission(false, false, 128, 0, 128, 512), ReconcileAdmission::Full);
    assert_eq!(reconcile_admission(false, false, 127, 385, 128, 512), ReconcileAdmission::Full);
    assert_eq!(reconcile_admission(false, false, 127, 384, 128, 512), ReconcileAdmission::CheckPeer);
}

#[test]
fn reconcile_peer_gate_keeps_exact_equality() {
    use cma_conversation_service::reconcile_wake_policy::reconcile_peer_full;
    assert!(!reconcile_peer_full(15, 16));
    assert!(reconcile_peer_full(16, 16));
    assert!(!reconcile_peer_full(17, 16));
}

#[test]
fn count_every_pending_key_for_the_exact_peer() {
    use cma_conversation_service::reconcile_wake_policy::relay_pending_peer_count;
    assert_eq!(relay_pending_peer_count(&["b", "a", "A", "a"], "a"), 2);
    assert_eq!(relay_pending_peer_count(&["a", "b", "A"], "a"), 1);
    assert_eq!(relay_pending_peer_count(&["b", "A"], "a"), 0);
    assert_eq!(relay_pending_peer_count(&[], "a"), 0);
}
