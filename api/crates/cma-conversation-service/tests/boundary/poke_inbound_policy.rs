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
