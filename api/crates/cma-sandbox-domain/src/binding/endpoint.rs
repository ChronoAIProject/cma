// Transport parsing belongs to the interface and adapter. Retained authority
// still requires one bounded, nonempty destination without control characters.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("endpoint_spec.rs");

#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_endpoint_rule(value@, result)))]
pub fn valid_tool_endpoint(value: &str) -> bool {
    !value.as_bytes().is_empty()
        && value.as_bytes().len() <= 4096
        && value.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(ok: bool => ensures ok == endpoint_scalar(scalar)))]
            |scalar: char| {
                let code = scalar as u32;
                !scalar.is_whitespace() && code >= 32 && (code < 127 || code > 159)
            },
        )
}
