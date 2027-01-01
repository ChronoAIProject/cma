use cma_runtime_wire::provider_finality::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deployment_metadata_policy_spec.rs");

/// Provider labels preserve the exact text and require a canonical bounded UTF-8 identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures metadata_text_rule(text, bound, valid)))]
pub fn metadata_text_valid(text: &str, bound: usize) -> bool {
    text.len() <= bound && identifier(text)
}

// Rule — Parse the canonical positive decimal generation within the unsigned range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_generation_rule(bytes@, result)))]
pub fn metadata_generation(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes[0] == b'0' {
        return None;
    }
    let mut value = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            value as int == decimal_bytes_value(bytes@.take(index as int)),
            bytes@.len() > 0, bytes@[0] != b'0',
            forall |i: int| 0 <= i < index ==> ascii_decimal_byte(#[trigger] bytes@[i]),
    ))]
    for index in 0..bytes.len() {
        let digit = bytes[index];
        if !digit.is_ascii_digit() {
            return None;
        }
        let next = (value as u128) * 10 + u128::from(digit - b'0');
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@.take((index + 1) as int).drop_last() =~= bytes@.take(index as int));
            assert(decimal_bytes_value(bytes@.take((index + 1) as int)) == next);
        }
        if next > u128::from(u64::MAX) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn decimal_prefix_bound(bytes: Seq<u8>, size: int)
                    requires 0 <= size <= bytes.len(), ascii_decimal_sequence(bytes),
                    ensures 0 <= decimal_bytes_value(bytes.take(size)) <= decimal_bytes_value(bytes),
                    decreases bytes.len(),
                {
                    if bytes.len() as int == size {
                        assert(bytes.take(size) =~= bytes);
                        if size > 0 {
                            decimal_prefix_bound(bytes.drop_last(), size - 1);
                        }
                    } else {
                        decimal_prefix_bound(bytes.drop_last(), size);
                        decimal_prefix_bound(bytes.drop_last(), bytes.len() - 1);
                        assert(bytes.drop_last().take(size) =~= bytes.take(size));
                    }
                }
                if ascii_decimal_sequence(bytes@) {
                    decimal_prefix_bound(bytes@, (index + 1) as int);
                }
            }
            return None;
        }
        value = next as u64;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(bytes@.take(bytes@.len() as int) =~= bytes@); }
    if value > 0 {
        Some(value)
    } else {
        None
    }
}

