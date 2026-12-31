//! Scalar rules shared by the operator configuration readers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scalar_config_decision_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const POLICY_MAX_BYTES: usize = 65_536;

// Rule — Return the original required setting only if it contains any non-whitespace character.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures required_value_rule(value, selected)))]
pub fn required_value(value: Option<String>) -> Option<String> {
    let Some(raw) = value else {
        return None;
    };
    let mut chars = raw.chars();
    let mut nonblank = false;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut seen = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant_except_break
            0 <= seen <= raw@.len(), !nonblank,
            chars.remaining() == raw@.skip(seen),
            crate::config_list_decision::config_whitespace(raw@, 0, seen),
        ensures nonblank == !crate::config_list_decision::config_whitespace(raw@, 0, raw@.len() as int),
        decreases chars.remaining().len(),
    ))]
    loop {
        let Some(ch) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(seen == raw@.len()); }
            break;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(ch == raw@[seen]); }
        if !ch.is_whitespace() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!crate::config_list_decision::config_whitespace(raw@, 0, raw@.len() as int));
            }
            nonblank = true;
            break;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(chars.remaining() =~= raw@.skip(seen + 1));
            seen = seen + 1;
        }
    }
    if nonblank { Some(raw) } else { None }
}

// Rule — The endpoints are valid and an inverted interval admits no value.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unsigned_interval_rule(value, minimum, maximum, allowed)))]
pub fn unsigned_in_range(value: u64, minimum: u64, maximum: u64) -> bool {
    minimum <= value && value <= maximum
}

// Rule — Use the default only for a missing setting. A supplied value must be
// an unsigned decimal without a leading plus, inside the caller's inclusive bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(value =>
    ensures optional_unsigned_setting_rule(raw, default, minimum, maximum, value),
))]
pub fn optional_unsigned_setting(
    raw: Option<&[u8]>,
    default: u64,
    minimum: u64,
    maximum: u64,
) -> Option<u64> {
    let Some(raw) = raw else {
        return Some(default);
    };
    let value = unsigned_decimal(raw, false)?;
    if unsigned_in_range(value, minimum, maximum) {
        Some(value)
    } else {
        None
    }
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsignedRefusal {
    Unrepresentable,
    OutsideRange,
    Zero,
}

// Rule — Apply the configured minimum and u32 ceiling before rejecting zero.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures positive_u32_rule(value, minimum, selected),
))]
pub fn positive_u32_value(value: u64, minimum: u32) -> Result<u32, UnsignedRefusal> {
    if value < u64::from(minimum) || value > u64::from(u32::MAX) {
        Err(UnsignedRefusal::OutsideRange)
    } else if value == 0 {
        Err(UnsignedRefusal::Zero)
    } else {
        Ok(value as u32)
    }
}

// Rule — Reject unrepresentable input before checking the configured platform-size interval.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures bounded_usize_rule(value, minimum, maximum, selected),
))]
pub fn bounded_usize(
    value: u64,
    minimum: usize,
    maximum: usize,
) -> Result<usize, UnsignedRefusal> {
    if value as u128 > usize::MAX as u128 {
        return Err(UnsignedRefusal::Unrepresentable);
    }
    let narrowed = value as usize;
    if narrowed < minimum || narrowed > maximum {
        return Err(UnsignedRefusal::OutsideRange);
    }
    Ok(narrowed)
}

// Rule — Parse the positive u32 setting with an optional leading plus before checking its range.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures positive_u32_setting_rule(raw@, minimum, selected),
))]
pub fn positive_u32_setting(raw: &[u8], minimum: u32) -> Result<u32, UnsignedRefusal> {
    match unsigned_decimal(raw, true) {
        Some(value) => positive_u32_value(value, minimum),
        None => Err(UnsignedRefusal::Unrepresentable),
    }
}

// Rule — Parse a platform-size setting with an optional leading plus before checking its interval.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures bounded_usize_setting_rule(raw@, minimum, maximum, selected),
))]
pub fn bounded_usize_setting(
    raw: &[u8],
    minimum: usize,
    maximum: usize,
) -> Result<usize, UnsignedRefusal> {
    match unsigned_decimal(raw, true) {
        Some(value) => bounded_usize(value, minimum, maximum),
        None => Err(UnsignedRefusal::Unrepresentable),
    }
}

// Rule — Keep the exact backup limit when it fits u16, including zero for later validation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures backup_limit_width_rule(value, selected)))]
pub fn backup_limit_width(value: u64) -> Option<u16> {
    if value <= u16::MAX as u64 {
        Some(value as u16)
    } else {
        None
    }
}

// Rule — Admit a runtime migration policy only within the operator file size cap.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures policy_bytes_rule(bytes, allowed)))]
pub fn policy_bytes_within_limit(bytes: usize) -> bool {
    bytes <= POLICY_MAX_BYTES
}
