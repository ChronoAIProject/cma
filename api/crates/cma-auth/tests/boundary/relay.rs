use cma_auth::rules::{relay_ingress_recent, relay_peer_remaining, relay_target_matches};

#[test]
fn target_requires_the_exact_method_and_digest() {
    let target = [1; 32];
    let other = [2; 32];
    assert!(relay_target_matches(Some(("GET", &target)), "GET", &target));
    assert!(!relay_target_matches(
        Some(("GET", &target)),
        "POST",
        &target
    ));
    assert!(!relay_target_matches(Some(("GET", &target)), "GET", &other));
    assert!(!relay_target_matches(None, "GET", &target));
}

#[test]
fn ingress_and_peer_expiry_keep_their_distinct_edges() {
    assert!(relay_ingress_recent(9, 10));
    assert!(!relay_ingress_recent(10, 10));
    assert_eq!(relay_peer_remaining(None), None);
    assert_eq!(relay_peer_remaining(Some(0)), None);
    assert_eq!(relay_peer_remaining(Some(1)), Some(1));
    assert_eq!(
        relay_peer_remaining(Some(9_000_000_000)),
        Some(9_000_000_000)
    );
    assert_eq!(relay_peer_remaining(Some(9_000_000_001)), None);
    assert_eq!(relay_peer_remaining(Some(u128::MAX)), None);
}

#[test]
fn peer_claim_uses_the_shortest_live_horizon() {
    use cma_auth::rules::relay_peer_claim_horizon;

    assert_eq!(relay_peer_claim_horizon(Some(9), Some(3), Some(5)), Some(3));
    assert_eq!(relay_peer_claim_horizon(Some(3), Some(9), Some(5)), Some(3));
    assert_eq!(relay_peer_claim_horizon(Some(5), Some(9), Some(3)), Some(3));
    assert_eq!(relay_peer_claim_horizon(Some(9), None, Some(5)), None);
    assert_eq!(relay_peer_claim_horizon(Some(9), Some(3), Some(0)), None);
    assert_eq!(
        relay_peer_claim_horizon(Some(u128::MAX), Some(u128::MAX), Some(u128::MAX)),
        Some(9_000_000_000)
    );
}
