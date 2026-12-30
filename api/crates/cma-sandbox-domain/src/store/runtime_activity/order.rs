#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("order_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNTIME_ACTIVITY_MAX_ROWS: usize = 512;

/// The bound applies independently to each collection in the activity vector.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_count_rule(rows, result)))]
pub fn activity_row_count_allowed(rows: usize) -> bool {
    rows <= RUNTIME_ACTIVITY_MAX_ROWS
}

/// Capture must have room for one more row before appending it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_row_available_rule(rows, result)))]
pub fn activity_row_available(rows: usize) -> bool {
    rows < RUNTIME_ACTIVITY_MAX_ROWS
}

/// A complete captured log fits the retention cap and ends at the published sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_log_count_rule(rows, published, result)))]
pub fn capture_log_count_matches(rows: usize, published: usize) -> bool {
    rows <= 4_096 && rows == published
}

/// Compare the UTF-8 bytes in strict order. Equal IDs are duplicate rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_order_rule(left, right, result)))]
pub fn activity_ids_ordered(left: &[u8], right: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len(), index <= right.len(),
            equal_prefix(left@, right@, index as int),
        decreases left.len() - index,
    ))]
    while index < left.len() && index < right.len() {
        if left[index] != right[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let a = left@;
                let b = right@;
                let first = index as int;
                assert(!(a.len() < b.len() && equal_prefix(a, b, a.len() as int))) by {
                    if a.len() < b.len() && equal_prefix(a, b, a.len() as int) {
                        assert(a[first] == b[first]);
                    }
                }
                assert forall |i: int| 0 <= i < a.len() && i < b.len()
                    && equal_prefix(a, b, i) && #[trigger] a[i] < b[i] implies i == first by {
                    if i < first {
                        assert(a[i] == b[i]);
                    }
                    if i > first {
                        assert(a[first] == b[first]);
                    }
                }
            }
            return left[index] < right[index];
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|i: int| 0 <= i < left@.len() && i < right@.len()
            implies #[trigger] left@[i] == right@[i] by {
            assert(i < index);
        }
    }
    left.len() < right.len()
}
