use cma_conversation_service::reconcile_wake_policy::{reconcile_wake_owner, ReconcileOwner};

#[test]
fn reconcile_routes_only_to_the_current_local_or_exact_queued_owner() {
    assert_eq!(reconcile_wake_owner("local", "local", "local"), ReconcileOwner::Local);
    assert_eq!(reconcile_wake_owner("local", "local", "peer"), ReconcileOwner::Local);
    assert_eq!(reconcile_wake_owner("peer", "local", "peer"), ReconcileOwner::QueuedPeer);
    assert_eq!(reconcile_wake_owner("new", "local", "peer"), ReconcileOwner::Changed);
    assert_eq!(reconcile_wake_owner("PEER", "local", "peer"), ReconcileOwner::Changed);
}
