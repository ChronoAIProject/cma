//! Admission and lane custody for retained PreparedBuffer receipts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_wake_policy_spec.rs");

/// Maximum receipts this member can hold for its PreparedBuffer worker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_HELD: usize = 1024;

// Rule — A member holds another receipt only while its retained count is below 1,024.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures prepared_handoff_available_rule(held, available)))]
pub fn prepared_handoff_available(held: usize) -> bool {
    held < MAX_HELD
}

// Rule — A picking pass keeps a receipt only when the receipt's exact bucket is in the pass.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures prepared_bucket_owned_rule(owned, bucket, retain)))]
pub fn prepared_bucket_owned(owned: &[u16], bucket: u16) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= owned.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] owned@[i] != bucket,
        decreases owned.len() - index,
    ))]
    while index < owned.len() {
        if owned[index] == bucket {
            return true;
        }
        index += 1;
    }
    false
}
