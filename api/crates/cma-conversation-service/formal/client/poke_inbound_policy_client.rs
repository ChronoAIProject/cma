use cma_conversation_service::poke_inbound_policy::{poke_peer, poke_target};
use vstd::prelude::*;

verus! {

pub fn check_poke_target(expected: &str, actual: &str) {
    proof { reveal_strlit("/hint"); reveal_strlit("/hint?extra"); }
    let exact = poke_target("/hint", Some("/hint"));
    let query = poke_target("/hint", Some("/hint?extra"));
    let absent = poke_target("/hint", None);
    assert(exact && !query && !absent); // checks poke_target_rule with check_poke_target in poke_inbound_policy::poke_target_requires_the_exact_original_path
    let observed = poke_target(expected, Some(actual));
    assert(observed <==> expected@ == actual@);
}

pub fn check_poke_peer(local: &str, sender: &str, receiver: &str) {
    proof { reveal_strlit("local"); reveal_strlit("peer"); reveal_strlit("other"); }
    let directed = poke_peer("local", "peer", "local");
    let same_sender = poke_peer("local", "local", "local");
    let different_receiver = poke_peer("local", "peer", "other");
    assert(directed && !same_sender && !different_receiver); // checks poke_peer_rule with check_poke_peer in poke_inbound_policy::poke_peer_requires_a_nonlocal_sender_and_the_local_receiver
    let observed = poke_peer(local, sender, receiver);
    assert(observed <==> local@ == receiver@ && local@ != sender@);
}

}
