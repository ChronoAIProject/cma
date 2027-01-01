use cma_conversation_service::poke_inbound_policy::{poke_bucket, poke_peer, poke_refresh, poke_target, RefreshRefusal};
use vstd::prelude::*;

verus! {

pub fn check_poke_target(expected: &str, actual: &str) {
    proof { reveal_strlit("/hint"); reveal_strlit("/hint?extra"); }
    let exact = poke_target("/hint", Some("/hint"));
    let query = poke_target("/hint", Some("/hint?extra"));
    let absent = poke_target("/hint", None);
    assert(exact && !query && !absent); // checks poke_target_rule with poke_inbound_policy_client::check_poke_target in poke_inbound_policy::poke_target_requires_the_exact_original_path
    let observed = poke_target(expected, Some(actual));
    assert(observed <==> expected@ == actual@);
}

pub fn check_poke_peer(local: &str, sender: &str, receiver: &str) {
    proof { reveal_strlit("local"); reveal_strlit("peer"); reveal_strlit("other"); }
    let directed = poke_peer("local", "peer", "local");
    let same_sender = poke_peer("local", "local", "local");
    let different_receiver = poke_peer("local", "peer", "other");
    assert(directed && !same_sender && !different_receiver); // checks poke_peer_rule with poke_inbound_policy_client::check_poke_peer in poke_inbound_policy::poke_peer_requires_a_nonlocal_sender_and_the_local_receiver
    let observed = poke_peer(local, sender, receiver);
    assert(observed <==> local@ == receiver@ && local@ != sender@);
}

pub fn check_poke_bucket(bucket: u16, count: u16) {
    let last = poke_bucket(1023, 1024);
    let outside = poke_bucket(1024, 1024);
    assert(last && !outside); // checks poke_bucket_rule with poke_inbound_policy_client::check_poke_bucket in poke_inbound_policy::poke_bucket_ends_before_the_bucket_count
    let actual = poke_bucket(bucket, count);
    assert(actual <==> bucket < count);
}

pub fn check_poke_refresh(view: u64) {
    let closing = poke_refresh(false, Some(view), true);
    let exact = poke_refresh(true, Some(view), false);
    assert(closing == Err(RefreshRefusal::Unavailable) && exact == Ok(view)); // checks poke_refresh_rule with poke_inbound_policy_client::check_poke_refresh in poke_inbound_policy::poke_refresh_preserves_availability_and_membership_precedence
    let absent = poke_refresh::<u64>(true, None, false);
    let unconfirmed = poke_refresh::<u64>(true, None, true);
    assert(absent == Err(RefreshRefusal::Unavailable) && unconfirmed == Err(RefreshRefusal::Unconfirmed));
}

}
