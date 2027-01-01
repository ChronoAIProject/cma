use cma_conversation_domain::observation_cache::rules::{
    cache_entry_key, cache_key_position, cache_keys_equal, cache_needs_eviction,
};
use vstd::prelude::*;

verus! {

fn check_cache_keys_equal() {
    let key: &[u8] = &[0u8, 255];
    let prefix_key: &[u8] = &[0u8];
    let changed: &[u8] = &[0u8, 254];
    assert(key@.len() == 2 && prefix_key@.len() == 1);
    assert(key@[1] != changed@[1]);
    let same = cache_keys_equal(key, key);
    let prefix = cache_keys_equal(prefix_key, key);
    let last = cache_keys_equal(changed, key);
    assert(same && !prefix && !last); // checks cache_keys_equal_rule with check_cache_keys_equal in observation_cache::keys_compare_every_byte_and_the_length
}

fn check_cache_key_position() {
    let mut near = Vec::new();
    near.push(6u8);
    let mut first = Vec::new();
    first.push(7u8);
    let mut later = Vec::new();
    later.push(7u8);
    let front: &[(Vec<u8>, u8, usize)] = &[(near, 1, 10), (first, 2, 20)];
    let back: &[(Vec<u8>, u8, usize)] = &[(later, 3, 30)];
    let key: &[u8] = &[7u8];
    let missing: &[u8] = &[8u8];
    assert(front@.len() == 2 && back@.len() == 1);
    assert(front@[0].0@ =~= seq![6u8]);
    assert(front@[1].0@ =~= key@ && back@[0].0@ =~= key@);
    assert(key@ =~= seq![7u8] && missing@ =~= seq![8u8]);
    let empty: &[(Vec<u8>, u8, usize)] = &[];
    let ghost entries = front@ + back@;
    assert(entries.len() == 3);
    assert(cache_entry_key(entries, 0) =~= seq![6u8]);
    assert(cache_entry_key(entries, 1) =~= key@);
    assert(cache_entry_key(entries, 2) =~= key@);
    assert(empty@ + back@ =~= back@);
    assert(cache_entry_key(back@, 0) =~= key@);
    assert forall|i: int| 0 <= i < 3 implies #[trigger] cache_entry_key(entries, i) != missing@ by {
        assert(i == 0 || i == 1 || i == 2);
    }
    let oldest = cache_key_position(front, back, key);
    let wrapped = cache_key_position(empty, back, key);
    let absent = cache_key_position(front, back, missing);
    assert(wrapped == Some(0usize));
    assert(absent is None);
    assert(oldest == Some(1usize)); // checks cache_key_position_rule with check_cache_key_position in observation_cache::keys_compare_every_byte_and_the_length
}

fn check_cache_needs_eviction() {
    let fits = cache_needs_eviction(67108863, 1, 255);
    let bytes = cache_needs_eviction(67108863, 2, 255);
    let count = cache_needs_eviction(0, 1, 256);
    let overflow = cache_needs_eviction(usize::MAX, 1, 1);
    assert(!fits && bytes && count && overflow); // checks cache_needs_eviction_rule with check_cache_needs_eviction in observation_cache::eviction_respects_count_weight_and_replacement
}

}
