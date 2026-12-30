//! Validate the two distinct Gateway identifier formats.
use super::target_id;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("target_text_spec.rs");

// Rule — Reject all Unicode control scalars, including the two-byte C1 range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_text_rule(value, result)))]
pub fn contains_control(value: &str) -> bool {
    value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == control(scalar)))]
        |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
    )
}

// Rule — Only leading or trailing Unicode whitespace makes an identifier padded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unpadded_text_rule(value, result)))]
pub fn has_no_edge_space(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        None => true,
        Some(first) => {
            !first.is_whitespace() && !chars.next_back().unwrap_or(first).is_whitespace()
        }
    }
}

// Rule — Validate channel and key identifiers with the supplied UTF-8 byte bound and no edge whitespace.
#[allow(
    clippy::needless_as_bytes,
    reason = "Verus links the byte slice to the UTF-8 view"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_target_id_rule(value, maximum, result)))]
pub fn valid_id(value: &str, maximum: usize) -> bool {
    target_id(
        value.as_bytes().len(),
        maximum,
        has_no_edge_space(value),
        value == "." || value == "..",
        contains_control(value),
    )
}

// Rule — Connection references allow noncontrol whitespace and return the supplied refusal unchanged.
#[allow(
    clippy::needless_as_bytes,
    reason = "Verus links the byte slice to the UTF-8 view"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_reference_rule(value, unavailable, result)))]
pub fn connection_reference<E>(value: &str, unavailable: E) -> Result<(), E> {
    if target_id(
        value.as_bytes().len(),
        4096,
        true,
        value == "." || value == "..",
        contains_control(value),
    ) {
        Ok(())
    } else {
        Err(unavailable)
    }
}
