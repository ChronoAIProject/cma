use cma_conversation_service::poke_inbound_policy::{poke_peer, poke_target};

#[test]
fn poke_target_requires_the_exact_original_path() {
    assert!(poke_target("/hint", Some("/hint")));
    assert!(!poke_target("/hint", Some("/hint?extra")));
    assert!(!poke_target("/hint", Some("/hint/")));
    assert!(!poke_target("/hint", None));
}

#[test]
fn poke_peer_requires_a_nonlocal_sender_and_the_local_receiver() {
    assert!(poke_peer("local", "peer", "local"));
    assert!(!poke_peer("local", "local", "local"));
    assert!(!poke_peer("local", "peer", "other"));
    assert!(!poke_peer("local", "peer", "LOCAL"));
}

#[test]
fn poke_bucket_ends_before_the_bucket_count() {
    use cma_conversation_service::poke_inbound_policy::poke_bucket;
    assert!(poke_bucket(0, 1024));
    assert!(poke_bucket(1023, 1024));
    assert!(!poke_bucket(1024, 1024));
    assert!(!poke_bucket(0, 0));
}

#[test]
fn poke_refresh_preserves_availability_and_membership_precedence() {
    use cma_conversation_service::poke_inbound_policy::{poke_refresh, RefreshRefusal};
    assert_eq!(poke_refresh(false, Some(17), true), Err(RefreshRefusal::Unavailable));
    assert_eq!(poke_refresh(true, Some(17), false), Ok(17));
    assert_eq!(poke_refresh::<u64>(true, None, false), Err(RefreshRefusal::Unavailable));
    assert_eq!(poke_refresh::<u64>(true, None, true), Err(RefreshRefusal::Unconfirmed));
}
