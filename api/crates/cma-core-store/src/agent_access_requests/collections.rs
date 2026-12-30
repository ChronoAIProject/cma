#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("collections_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

/// Find a spelling among the first `end` entries.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires list_covers_prefix(values@, end),
    ensures text_in_prefix(values@, end, target, found)
))]
pub fn contains_text(values: &[&str], end: usize, target: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= end <= values.len(),
            forall |i: int| 0 <= i < index ==> values@[i]@ != target@,
        decreases end - index
    ))]
    while index < end {
        if values[index] == target {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures command_history_matches(previous@, active, valid)))]
pub fn command_history_is_valid(previous: &[&str], active: Option<&str>) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= previous.len(),
            forall |i: int| 0 <= i < index ==> historical_command_matches(previous@, active, i),
        decreases previous.len() - index
    ))]
    while index < previous.len() {
        let id = previous[index];
        if id.is_empty()
            || matches!(active, Some(current) if current == id)
            || contains_text(previous, index, id)
        {
            proof! {
                assert(!historical_command_matches(previous@, active, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures approval_key_hash_width(bytes, valid)))]
pub fn approval_key_hash_is_valid(bytes: usize) -> bool {
    bytes == 64
}

/// Compare the byte order used by Rust string ordering.
#[cfg_attr(verus_keep_ghost, verus_spec(before => ensures byte_order_matches(left@, right@, before)))]
pub fn bytes_precede(left: &[u8], right: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len() && index <= right.len(),
            forall |i: int| 0 <= i < index ==> left@[i] == right@[i],
        decreases left.len() - index
    ))]
    while index < left.len() && index < right.len() {
        if left[index] != right[index] {
            proof! {
                let position = index as int;
                assert(first_divergence(left@, right@, position));
                if left@[position] > right@[position] {
                    assert(!same_prefix(left@, right@, left@.len() as int));
                    assert forall |k: int| #[trigger] first_divergence(left@, right@, k)
                        implies left@[k] >= right@[k] by {
                        if k < position {
                            assert(left@[k] == right@[k]);
                        } else if k > position {
                            assert(left@[position] == right@[position]);
                        }
                    }
                }
            }
            return left[index] < right[index];
        }
        index += 1;
    }
    left.len() < right.len()
}

#[cfg_attr(verus_keep_ghost, verus_spec(sorted => ensures service_order_matches(services@, sorted)))]
pub fn approved_services_are_sorted(services: &[&[u8]]) -> bool {
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index, index <= services.len() || services.len() == 0,
            forall |i: int| 1 <= i < index && i < services.len()
                ==> #[trigger] in_service_order(services@, i),
        decreases services.len() - index
    ))]
    while index < services.len() {
        if !bytes_precede(services[index - 1], services[index]) {
            proof! {
                assert(!in_service_order(services@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures approval_retains_proposed_services(proposed@, services@, covered)))]
pub fn approved_services_cover(proposed: &[&str], services: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= proposed.len(),
            forall |i: int| 0 <= i < index ==> retained_service(proposed@, services@, i),
        decreases proposed.len() - index
    ))]
    while index < proposed.len() {
        if !contains_text(services, services.len(), proposed[index]) {
            proof! {
                assert(!retained_service(proposed@, services@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}
