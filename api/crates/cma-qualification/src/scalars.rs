//! Scalar encodings shared by the qualification plan and the evidence reader.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("scalars_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == safe_integer_rule(number)))]
pub(crate) fn safe_positive(number: u64) -> bool {
    (1..=9_007_199_254_740_991).contains(&number)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == timestamp_rule(value)))]
pub(crate) fn timestamp_value(value: u128) -> bool {
    value < 1_000_000_000_000_000_000_000_000_000_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == decimal_rule(bytes@)))]
pub(crate) fn decimal_timestamp(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 30 || (bytes.len() > 1 && bytes[0] == b'0') {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(), 1 <= bytes.len() <= 30,
            bytes.len() == 1 || bytes@[0] != b'0',
            forall|j: int| 0 <= j < i ==> b'0' <= #[trigger] bytes@[j] <= b'9',
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == hex_rule(bytes@, length)))]
pub(crate) fn lower_hex(bytes: &[u8], length: usize) -> bool {
    if bytes.len() != length {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len() == length,
            forall|j: int| 0 <= j < i
                ==> (b'0' <= #[trigger] bytes@[j] <= b'9' || b'a' <= bytes@[j] <= b'f'),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == build_rule(version, declared@, running@)))]
pub(crate) fn plan_build(version: u16, declared: &[u8], running: &[u8]) -> bool {
    if version != 1 || !lower_hex(running, 40) || declared.len() != running.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= declared.len() == running.len() == 40,
            version == 1, hex_rule(running@, 40),
            forall|j: int| 0 <= j < i ==> #[trigger] declared@[j] == running@[j],
        decreases declared.len() - i
    ))]
    while i < declared.len() {
        if declared[i] != running[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == identifier_rule(bytes@)))]
pub(crate) fn identifier(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 128 || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(), 1 <= bytes.len() <= 128, alphanumeric(bytes@[0]),
            forall|j: int| 0 <= j < i ==> identifier_byte(#[trigger] bytes@[j]),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'_' | b'.' | b':' | b'-') {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == path_rule(bytes@)))]
pub(crate) fn artifact_path(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 256 {
        return false;
    }
    let first = bytes[0];
    if !first.is_ascii_alphanumeric() && !matches!(first, b'-' | b'_') {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(), 1 <= bytes.len() <= 256, path_start(bytes@[0]),
            forall|j: int| 0 <= j < i ==> path_byte(#[trigger] bytes@[j]),
            forall|j: int| 0 <= j < i && #[trigger] bytes@[j] == b'/'
                ==> valid_component_start(bytes@, j + 1),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'-' | b'_' | b'.' | b'/') {
            return false;
        }
        if byte == b'/' {
            if i + 1 == bytes.len() || bytes[i + 1] == b'/' {
                return false;
            }
            if bytes[i + 1] == b'.' {
                if i + 2 == bytes.len() || bytes[i + 2] == b'/' {
                    return false;
                }
                if bytes[i + 2] == b'.' && (i + 3 == bytes.len() || bytes[i + 3] == b'/') {
                    return false;
                }
            }
        }
        i += 1;
    }
    true
}
