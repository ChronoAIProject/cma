//! Canonical minimum delay for the account-erasure transaction drain.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("erasure_config_spec.rs");

// Rule — Accept an unpadded unsigned decimal from 120 through 86400 inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_rule(raw@, result)))]
pub fn parse_transaction_drain(raw: &[u8]) -> Option<u64> {
    let len = raw.len();
    if !matches!(len, 3..=5) || raw[0] == b'0' {
        return None;
    }
    let mut value = 0_u64;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            3 <= len <= 5, len == raw.len(), raw@[0] != b'0',
            index <= len,
            value <= 99_999,
            index < 5 ==> value <= 9_999,
            index < 4 ==> value <= 999,
            index < 3 ==> value <= 99,
            index < 2 ==> value <= 9,
            index == 0 ==> value == 0,
            forall|position: int| 0 <= position < index
                ==> 48 <= #[trigger] raw@[position] <= 57,
            value as int == decimal_value(raw@, index as int),
        decreases len - index
    ))]
    while index < len {
        let digit = raw[index];
        if !digit.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u64::from(digit - b'0');
        index += 1;
    }
    if !matches!(value, 120..=86400) {
        return None;
    }
    Some(value)
}
