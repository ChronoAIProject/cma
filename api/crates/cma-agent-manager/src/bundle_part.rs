//! Read a positive canonical decimal feature bundle part number.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bundle_part_spec.rs");

// Rule — A numbered part uses the unpadded ASCII decimal representation of a positive u64.
#[cfg_attr(verus_keep_ghost, verus_spec(part => ensures bundle_part_rule(suffix@, part)))]
pub fn bundle_part_number(suffix: &[u8]) -> Option<u64> {
    let len = suffix.len();
    if len == 0 || len > 20 || suffix[0] == b'0' {
        return None;
    }
    let mut value = 0_u128;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= len <= 20, len == suffix.len(), suffix@[0] != b'0',
            index <= len,
            value as int == part_value(suffix@, index as int),
            0 <= value < decimal_scale(index as int),
            index > 0 ==> value > 0,
            forall|i: int| 0 <= i < index ==> 48 <= #[trigger] suffix@[i] <= 57,
        decreases len - index
    ))]
    while index < len {
        let digit = suffix[index];
        if !digit.is_ascii_digit() {
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn scale_at_most_twenty(count: int)
                requires 0 <= count <= 20
                ensures 1 <= decimal_scale(count) <= decimal_scale(20)
                decreases 20 - count
            {
                if count < 20 {
                    scale_at_most_twenty(count + 1);
                    assert(decimal_scale(count + 1) == 10 * decimal_scale(count));
                } else {
                    assert(decimal_scale(20) == 100_000_000_000_000_000_000) by (compute_only);
                }
            }
            scale_at_most_twenty(index as int);
            assert(decimal_scale(20) == 100_000_000_000_000_000_000) by (compute_only);
            assert(decimal_scale(index as int + 1) == 10 * decimal_scale(index as int));
        }
        value = value * 10 + u128::from(digit - b'0');
        index += 1;
    }
    if value > u128::from(u64::MAX) {
        return None;
    }
    Some(value as u64)
}
