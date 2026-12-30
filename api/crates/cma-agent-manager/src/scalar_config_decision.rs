//! Scalar rules shared by the operator configuration readers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scalar_config_decision_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const POLICY_MAX_BYTES: usize = 65_536;

// Rule — Keep a required value only when it is present and nonblank after trimming.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures required_value_rule(value, nonblank, selected)))]
pub fn required_value<T>(value: Option<T>, nonblank: bool) -> Option<T> {
    if nonblank {
        value
    } else {
        None
    }
}

// Rule — The endpoints are valid and an inverted interval admits no value.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unsigned_interval_rule(value, minimum, maximum, allowed)))]
pub fn unsigned_in_range(value: u64, minimum: u64, maximum: u64) -> bool {
    minimum <= value && value <= maximum
}

// Rule — Read an unsigned decimal with optional leading plus where requested.
// Leading zeroes carry no bound, and the resulting value must fit in u64.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures unsigned_decimal_rule(raw@, allow_plus, value)))]
pub fn unsigned_decimal(raw: &[u8], allow_plus: bool) -> Option<u64> {
    let len = raw.len();
    let start = if allow_plus && len != 0 && raw[0] == b'+' {
        1
    } else {
        0
    };
    if start == len {
        return None;
    }
    let mut index = start;
    let mut value = 0_u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            len == raw.len(), start < len, start <= index <= len,
            start == unsigned_start(raw@, allow_plus),
            value as int == unsigned_value(raw@, start as int, index as int),
            forall|i: int| start <= i < index ==> 48 <= #[trigger] raw@[i] <= 57,
        decreases len - index
    ))]
    while index < len {
        let digit = raw[index];
        if !digit.is_ascii_digit() {
            return None;
        }
        let next = u128::from(value) * 10 + u128::from(digit - b'0');
        if next > u128::from(u64::MAX) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn unsigned_prefix_lower_bound(raw: Seq<u8>, start: int, prefix: int, end: int)
                    requires
                        0 <= start <= prefix <= end <= raw.len(),
                        unsigned_digits(raw, start),
                        unsigned_value(raw, start, prefix) >= 0,
                    ensures unsigned_value(raw, start, end) >= unsigned_value(raw, start, prefix),
                    decreases end - prefix
                {
                    if end > prefix {
                        unsigned_prefix_lower_bound(raw, start, prefix, end - 1);
                        assert(48 <= raw[end - 1] <= 57);
                    }
                }
                assert(unsigned_value(raw@, start as int, index as int + 1) == next as int);
                if unsigned_digits(raw@, start as int) {
                    unsigned_prefix_lower_bound(raw@, start as int, index as int + 1, len as int);
                }
            }
            return None;
        }
        value = next as u64;
        index += 1;
    }
    Some(value)
}

// Rule — A service ID token is 1 to 128 ASCII letters, digits, underscores, dashes or periods.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures service_id_token_rule(token@, allowed)))]
pub fn service_id_token_valid(token: &[u8]) -> bool {
    if token.is_empty() || token.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= token.len() <= 128, index <= token.len(),
            forall|i: int| 0 <= i < index ==> service_id_byte(#[trigger] token@[i]),
        decreases token.len() - index
    ))]
    while index < token.len() {
        let byte = token[index];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'-' | b'_' | b'.') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Require one to 64 distinct service IDs after removing empty entries and duplicates.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures service_id_count_rule(count, allowed)))]
pub fn service_id_count_valid(count: usize) -> bool {
    matches!(count, 1..=64)
}

// Rule — Admit a runtime migration policy only within the operator file size cap.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures policy_bytes_rule(bytes, allowed)))]
pub fn policy_bytes_within_limit(bytes: usize) -> bool {
    bytes <= POLICY_MAX_BYTES
}
