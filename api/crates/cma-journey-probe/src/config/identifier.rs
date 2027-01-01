//! Exact byte grammar for journey configuration and response identifiers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identifier_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures journey_identifier_rule(value, valid)))]
pub fn identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    if bytes[0] == b'.' && (bytes.len() == 1 || bytes.len() == 2 && bytes[1] == b'.') {
        return false;
    }
    bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == journey_identifier_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-' | b'.' | b':'),
    )
}
