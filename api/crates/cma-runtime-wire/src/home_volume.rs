#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_volume_spec.rs");

// Rule — Require a nonempty identifier of at most 256 UTF-8 bytes, free of
// Unicode control characters and edge whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == volume_identifier_rule(value)))]
pub fn identifier(value: &str) -> bool {
    crate::bounded_text::valid(value, 256, true)
}
