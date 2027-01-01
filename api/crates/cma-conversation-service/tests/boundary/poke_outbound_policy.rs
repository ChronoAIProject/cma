use cma_conversation_service::poke_outbound_policy::poke_recent_wake;

#[test]
fn warm_pool_keeps_the_exact_recent_wake_deadline() {
    assert_eq!(poke_recent_wake(true, Some(192u64)), Ok(Some(192)));
    assert_eq!(poke_recent_wake(false, Some(192u64)), Err(()));
    assert_eq!(poke_recent_wake::<u64>(true, None), Ok(None));
    assert_eq!(poke_recent_wake::<u64>(false, None), Ok(None));
}

#[test]
fn poke_routes_to_the_exact_observed_member() {
    use cma_conversation_service::{poke_outbound_policy::poke_route, prepared_wake_policy::WakeRoute};
    assert!(matches!(poke_route(None, "local", true), WakeRoute::NoCurrentView));
    assert!(matches!(poke_route(Some(None), "local", true), WakeRoute::NoOwner));
    assert!(matches!(poke_route(Some(Some("local")), "local", false), WakeRoute::Local));
    assert!(matches!(poke_route(Some(Some("peer")), "local", true), WakeRoute::Peer("peer")));
    assert!(matches!(poke_route(Some(Some("peer")), "local", false), WakeRoute::Unrouted));
}

#[test]
fn only_no_content_acknowledges_an_ordinary_poke() {
    use cma_conversation_service::poke_outbound_policy::poke_delivered;
    assert!(poke_delivered(204));
    for status in [200, 202, 403, 404, 429, 503] {
        assert!(!poke_delivered(status));
    }
}
