use std::cmp::Ordering;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attributes_policy_spec.rs");

// Rule — Skip zero bytes and return the next complete nonempty run from the observed name list.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_attribute_name_rule(names@, from, result)))]
pub fn next_attribute_name(names: &[u8], from: usize) -> Option<(usize, usize)> {
    if from >= names.len() {
        return None;
    }
    let mut start = from;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            from <= start <= names.len(),
            forall |i: int| from <= i < start ==> #[trigger] names@[i] == 0,
        decreases names.len() - start,
    ))]
    while start < names.len() && names[start] == 0 {
        start += 1;
    }
    if start == names.len() {
        return None;
    }
    let mut end = start + 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            from <= start < end <= names.len(),
            forall |i: int| from <= i < start ==> #[trigger] names@[i] == 0,
            forall |i: int| start <= i < end ==> #[trigger] names@[i] != 0,
        decreases names.len() - end,
    ))]
    while end < names.len() && names[end] != 0 {
        end += 1;
    }
    Some((start, end))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const TOTAL_LIMIT: usize = 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const ATTRIBUTE_LIMIT: usize = 128;

// Rule — Account for exactly one nonnegative observed attribute size within the archive byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_attribute_bytes_rule(used, observed, result)))]
pub fn bounded_attribute_bytes(used: usize, observed: isize) -> Option<(usize, usize)> {
    if observed < 0 {
        return None;
    }
    let bytes = observed as usize;
    let total = used.checked_add(bytes)?;
    if total <= TOTAL_LIMIT {
        Some((bytes, total))
    } else {
        None
    }
}

// Rule — Start reading a new attribute only below the maximum count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_attribute_count_rule(count, result)))]
pub fn attribute_slot_available(count: usize) -> bool {
    count < ATTRIBUTE_LIMIT
}

// Rule — The completed attribute read must have exactly the previously observed size.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_attribute_read_rule(expected, actual, result)))]
pub fn exact_attribute_read(expected: usize, actual: isize) -> bool {
    actual >= 0 && actual as usize == expected
}

// Rule — Compare the exact unsigned bytes, with the shorter equal prefix first.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures archive_byte_order_rule(left@, right@, order)))]
pub fn archive_byte_order(left: &[u8], right: &[u8]) -> Ordering {
    let common = left.len().min(right.len());
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            common <= left.len(), common <= right.len(),
            common == left.len() || common == right.len(),
            offset <= common,
            forall |i: int| 0 <= i < offset ==> #[trigger] left@[i] == right@[i],
        decreases common - offset,
    ))]
    while offset < common {
        if left[offset] < right[offset] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(archive_bytes_before(left@, right@)) by {
                    assert(0 <= (offset as int) < common);
                    assert(left@[offset as int] < right@[offset as int]);
                };
            }
            return Ordering::Less;
        }
        if right[offset] < left[offset] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(archive_bytes_before(right@, left@)) by {
                    assert(0 <= (offset as int) < common);
                    assert(right@[offset as int] < left@[offset as int]);
                };
            }
            return Ordering::Greater;
        }
        offset += 1;
    }
    if left.len() < right.len() {
        Ordering::Less
    } else if right.len() < left.len() {
        Ordering::Greater
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(left@ =~= right@); }
        Ordering::Equal
    }
}

// Rule — Compare encoded names first and use encoded values only for equal names.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures archive_attribute_order_rule(
    left_name@, left_value@, right_name@, right_value@, order
)))]
pub fn archive_attribute_order(
    left_name: &[u8],
    left_value: &[u8],
    right_name: &[u8],
    right_value: &[u8],
) -> Ordering {
    match archive_byte_order(left_name, right_name) {
        Ordering::Equal => archive_byte_order(left_value, right_value),
        order => order,
    }
}
