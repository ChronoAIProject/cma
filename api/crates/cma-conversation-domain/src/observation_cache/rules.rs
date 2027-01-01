//! Exact cache key lookup and eviction admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CACHED_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PAGES: usize = 256;

// Rule — A cache key matches exactly, including length and every byte.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures cache_keys_equal_rule(left, right, equal)))]
pub fn cache_keys_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        left.len() == right.len(), index <= left.len(),
        forall|i: int| 0 <= i < index ==> left@[i] == right@[i],
        decreases left.len() - index,
    ))]
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(left@ =~= right@);
    }
    true
}

// Rule — An exact key selects its oldest occurrence in the deque's logical order.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires front.len() + back.len() <= usize::MAX,
    ensures cache_key_position_rule(front@ + back@, key@, found),
))]
pub fn cache_key_position<T>(
    front: &[(Vec<u8>, T, usize)],
    back: &[(Vec<u8>, T, usize)],
    key: &[u8],
) -> Option<usize> {
    let length = front.len() + back.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        length == front.len() + back.len(), index <= length,
        forall|i: int| 0 <= i < index ==> cache_entry_key(front@ + back@, i) != key@,
        decreases length - index,
    ))]
    while index < length {
        let entry = if index < front.len() {
            &front[index]
        } else {
            &back[index - front.len()]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(entry.0@ == cache_entry_key(front@ + back@, index as int));
        }
        if cache_keys_equal(&entry.0, key) {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Inserting one page must keep the byte total within the limit and leave room for its entry.
#[cfg_attr(verus_keep_ghost, verus_spec(evict => ensures cache_needs_eviction_rule(held, added, pages, evict)))]
pub fn cache_needs_eviction(held: usize, added: usize, pages: usize) -> bool {
    held.saturating_add(added) > MAX_CACHED_BYTES || pages >= MAX_PAGES
}
