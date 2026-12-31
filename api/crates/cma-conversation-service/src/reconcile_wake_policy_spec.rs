verus! {

pub open spec fn reconcile_wake_owner_rule(
    current: &str,
    local: &str,
    queued: &str,
    destination: ReconcileOwner,
) -> bool {
    match destination {
        ReconcileOwner::Local => current@ == local@,
        ReconcileOwner::QueuedPeer => current@ != local@ && current@ == queued@,
        ReconcileOwner::Changed => current@ != local@ && current@ != queued@,
    }
}

}
