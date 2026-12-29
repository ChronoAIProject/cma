#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decimal_spec.rs");

// Rule — Render a canonical ASCII decimal with the specified numeric value.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result@ == unsigned_decimal_representation(value),
    decreases value,
))]
pub fn decimal_text(value: u64) -> String {
    let mut text = if value >= 10 {
        decimal_text(value / 10)
    } else {
        String::new()
    };
    text.push((b'0' + (value % 10) as u8) as char);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(unsigned_decimal_representation, 2);
        assert(text@ =~= unsigned_decimal_representation(value));
    }
    text
}

// Rule — Parse a nonzero-leading ASCII decimal value greater than one within the unsigned range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == decimal_successor_rule(bytes@)))]
pub fn parse_decimal(bytes: &[u8]) -> Option<u64> {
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
    if value > 1 {
        Some(value)
    } else {
        None
    }
}

// Rule — Strip the exact prefix and recognize the original first incarnation or a canonical numbered successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == parse_process_id_rule(prefix@, id@)))]
pub fn parse_process_id(prefix: &[u8], id: &[u8]) -> Option<u64> {
    if id.len() > 256 || prefix.len() > id.len() {
        return None;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix.len() <= id.len(), id.len() <= 256,
            forall |i: int| 0 <= i < index ==> #[trigger] prefix@[i] == id@[i],
    ))]
    for index in 0..prefix.len() {
        if prefix[index] != id[index] {
            return None;
        }
    }
    let remainder = &id[prefix.len()..];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= id@.take(prefix@.len() as int));
        assert(remainder@ =~= id@.skip(prefix@.len() as int));
    }
    let len = remainder.len();
    if len == 2 && remainder[0] == b'v' && remainder[1] == b'1' {
        return Some(1);
    }
    if len < 3
        || remainder[len - 3] != b':'
        || remainder[len - 2] != b'v'
        || remainder[len - 1] != b'1'
    {
        return None;
    }
    parse_decimal(&remainder[..len - 3])
}
