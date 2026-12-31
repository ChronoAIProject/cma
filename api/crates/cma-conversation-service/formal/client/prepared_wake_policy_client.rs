use cma_conversation_service::prepared_wake_policy::{prepared_bucket_owned, prepared_handoff_available};
use vstd::prelude::*;

verus! {

pub fn check_prepared_handoff_available(held: usize) {
    let last = prepared_handoff_available(1023);
    let full = prepared_handoff_available(1024);
    assert(last && !full); // checks prepared_handoff_available_rule with check_prepared_handoff_available in prepared_wake_policy::prepared_handoff_refuses_at_exact_capacity
    let observed = prepared_handoff_available(held);
    assert(observed <==> held < 1024);
}

pub fn check_prepared_bucket_owned(owned: &[u16], bucket: u16, index: usize) {
    let named = prepared_bucket_owned(&[4, 6], 6);
    let foreign = prepared_bucket_owned(&[4, 6], 5);
    assert(named && !foreign); // checks prepared_bucket_owned_rule with check_prepared_bucket_owned in prepared_wake_policy::pickup_keeps_only_exact_bucket_membership
    let empty = prepared_bucket_owned(&[], 6);
    assert(!empty);
    let observed = prepared_bucket_owned(owned, bucket);
    if index < owned.len() && owned[index] == bucket {
        assert(observed);
    }
    if !observed {
        assert(forall|i: int| 0 <= i < owned@.len() ==> #[trigger] owned@[i] != bucket);
    }
}

}
