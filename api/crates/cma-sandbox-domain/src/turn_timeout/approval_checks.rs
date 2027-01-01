#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("approval_checks_spec.rs");

#[allow(clippy::needless_as_bytes, reason = "Use the UTF-8 byte length in the proof")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_identifier_rule(value, max, result)))]
pub fn identifier(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.as_bytes().len() <= max
        && value.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == timeout_identifier_scalar(scalar)))]
            |scalar: char| {
                // Unicode General Category Cc, used by Rust char::is_control.
                let code = scalar as u32;
                code >= 32 && (code < 127 || code > 159)
            },
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_hex_rule(value, len, result)))]
pub fn hex(value: &str, len: usize) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != len {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == len, bytes@ == value.spec_bytes(),
            forall|i: int| 0 <= i < index ==> timeout_hex_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'0' <= byte && byte <= b'9')
            || (b'a' <= byte && byte <= b'f')
            || (b'A' <= byte && byte <= b'F'))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!timeout_hex_byte(value.spec_bytes()[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_binding_rule(
    operation, attempt, provider, digest, result
)))]
pub fn valid_approval_binding(operation: &str, attempt: &str, provider: &str, digest: &str) -> bool {
    identifier(operation, 256)
        && identifier(attempt, 256)
        && identifier(provider, 64)
        && hex(digest, 64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_clock_rule(now, valid_until, result)))]
pub fn approval_clock_valid(now: i64, valid_until: i64) -> bool {
    now <= valid_until
}
