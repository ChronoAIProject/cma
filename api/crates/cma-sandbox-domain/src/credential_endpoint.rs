//! Validate the retained binding destination before a credential can use it.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_endpoint_spec.rs");

/// Rule — A binding tool endpoint has 1 to 4096 UTF-8 bytes and contains no Unicode whitespace or control character.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    binding_tool_endpoint_result(endpoint, valid),
))]
pub fn valid_binding_tool_endpoint(endpoint: Option<&str>) -> bool {
    let Some(endpoint) = endpoint else {
        return true;
    };
    let bytes = endpoint.as_bytes();
    !bytes.is_empty() && bytes.len() <= 4096
        && !endpoint.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(whitespace: bool => ensures whitespace == scalar.is_whitespace()))]
            |scalar: char| scalar.is_whitespace(),
        )
        && !endpoint.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == endpoint_control(scalar)))]
            |scalar: char| matches!(scalar, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}
