verus! {

pub open spec fn outbound_peer_wake_rule(
    pending: bool, count: usize, total_limit: usize, peers: Option<&[&str]>, peer: &str,
    peer_limit: usize, result: &OutboundWakeAdmission,
) -> bool {
    let total_room = count < total_limit;
    let peer_full = peers matches Some(peers)
        && crate::reconcile_wake_policy::pending_peer_matches(peers@, peer) >= peer_limit;
    match result {
        OutboundWakeAdmission::Coalesced => pending,
        OutboundWakeAdmission::Full => !pending && (!total_room || peer_full),
        OutboundWakeAdmission::ObservePeers => !pending && total_room && peers is None,
        OutboundWakeAdmission::Insert => !pending && total_room && peers is Some && !peer_full,
    }
}
}
