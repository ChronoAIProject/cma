//! Admission policy for direct Runtime control credentials.

use crate::enforcement::{exact_bytes, lower_hex};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_credentials_spec.rs");

/// Accept the lowercase hexadecimal representation of a 256-bit token.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures control_token_format_rule(value@, valid)))]
pub fn control_token_valid(value: &[u8]) -> bool {
    lower_hex(value, 64)
}

/// Only the exact Runtime liveness and readiness paths skip this gate.
#[cfg_attr(verus_keep_ghost, verus_spec(exempt => ensures control_exempt_path_rule(path@, exempt)))]
pub fn control_request_exempt(path: &[u8]) -> bool {
    exact_bytes(path, b"/livez") || exact_bytes(path, b"/ready") || exact_bytes(path, b"/readyz")
}

/// The header iterator supplies its first value and whether a second is present.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures single_control_token_rule(first, repeated, selected)))]
pub fn single_control_token(first: Option<&[u8]>, repeated: bool) -> Option<&[u8]> {
    if repeated {
        return None;
    }
    first
}
