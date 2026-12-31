//! Canonical size rules for historical checkpoint object keys.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_part_layout_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PART_BYTES: u64 = 32 * 1024 * 1024;

/// Only keys for objects larger than a single part use the historical suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures checkpoint_uses_parts_rule(size, parts)))]
pub fn checkpoint_uses_parts(size: u64) -> bool {
    size > PART_BYTES
}

/// Decode a canonical decimal size within the multipart archive bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(size => ensures checkpoint_part_size_rule(raw@, maximum, size)))]
pub fn parse_checkpoint_part_size(raw: &[u8], maximum: u64) -> Option<u64> {
    if raw.is_empty() || raw[0] == b'0' {
        return None;
    }
    let mut size = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            raw@.len() > 0,
            raw@[0] != b'0',
            size <= maximum,
            size as int == part_size_decimal(raw@.take(index as int)),
            forall |i: int| 0 <= i < index ==> part_size_digit(#[trigger] raw@[i]),
    ))]
    for index in 0..raw.len() {
        let digit = raw[index];
        if !digit.is_ascii_digit() {
            return None;
        }
        let next = u128::from(size) * 10 + u128::from(digit - b'0');
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = raw@.take((index + 1) as int);
            assert(prefix.drop_last() =~= raw@.take(index as int));
            assert(part_size_decimal(prefix) == next);
        }
        if next > u128::from(maximum) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn part_size_prefix_bound(raw: Seq<u8>, length: int)
                    requires 0 <= length <= raw.len(), part_size_digits(raw),
                    ensures 0 <= part_size_decimal(raw.take(length)) <= part_size_decimal(raw),
                    decreases raw.len(),
                {
                    if raw.len() as int == length {
                        assert(raw.take(length) =~= raw);
                        if length > 0 {
                            part_size_prefix_bound(raw.drop_last(), length - 1);
                        }
                    } else {
                        part_size_prefix_bound(raw.drop_last(), length);
                        part_size_prefix_bound(raw.drop_last(), raw.len() - 1);
                        assert(raw.drop_last().take(length) =~= raw.take(length));
                    }
                }

                if part_size_digits(raw@) {
                    part_size_prefix_bound(raw@, (index + 1) as int);
                }
            }
            return None;
        }
        size = next as u64;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(raw@.take(raw@.len() as int) =~= raw@);
    }
    if checkpoint_uses_parts(size) {
        Some(size)
    } else {
        None
    }
}
