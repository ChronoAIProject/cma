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

pub open spec fn reconcile_admission_rule(
    pending_key: bool,
    recent_key: bool,
    pending: usize,
    recent: usize,
    pending_limit: usize,
    tracked_limit: usize,
    next: ReconcileAdmission,
) -> bool {
    let full = pending == pending_limit || (pending as int) + recent >= tracked_limit;
    match next {
        ReconcileAdmission::Coalesced => pending_key,
        ReconcileAdmission::RateLimited => !pending_key && recent_key,
        ReconcileAdmission::Full => !pending_key && !recent_key && full,
        ReconcileAdmission::CheckPeer => !pending_key && !recent_key && !full,
    }
}

pub open spec fn reconcile_peer_full_rule(pending: usize, limit: usize, full: bool) -> bool {
    full <==> pending == limit
}

pub open spec fn pending_peer_matches(pending: Seq<&str>, peer: &str) -> nat
    decreases pending.len()
{
    if pending.len() == 0 {
        0
    } else {
        pending_peer_matches(pending.drop_last(), peer)
            + if pending.last()@ == peer@ { 1nat } else { 0nat }
    }
}

pub open spec fn relay_pending_peer_count_rule(pending: Seq<&str>, peer: &str, count: usize) -> bool {
    count as nat == pending_peer_matches(pending, peer)
}

}
