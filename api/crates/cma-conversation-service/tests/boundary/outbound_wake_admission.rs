use cma_conversation_service::outbound_wake_admission::{OutboundWakeAdmission, outbound_peer_wake};

#[test]
fn outbound_wake_observes_peers_only_with_total_capacity() {
    use OutboundWakeAdmission::*;
    let peers = ["owner", "other", "owner"];
    assert_eq!(outbound_peer_wake(true, 3, 3, None, "owner", 2), Coalesced);
    assert_eq!(outbound_peer_wake(false, 3, 3, None, "owner", 2), Full);
    assert_eq!(outbound_peer_wake(false, 3, 4, None, "owner", 2), ObservePeers);
    assert_eq!(outbound_peer_wake(false, 3, 4, Some(&peers), "owner", 2), Full);
    assert_eq!(outbound_peer_wake(false, 3, 4, Some(&peers), "other", 2), Insert);
}
