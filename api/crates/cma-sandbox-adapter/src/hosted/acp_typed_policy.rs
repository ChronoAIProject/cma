//! Exact size decisions on observed typed JSON and schema container layouts.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_typed_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_NODES: usize = 8192;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures typed_shape_rule(nodes, depth, allowed)))]
pub fn typed_shape_allowed(nodes: usize, depth: usize) -> bool {
    nodes <= MAX_NODES && depth <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures typed_string_rule(bytes, maximum, allowed)))]
pub fn typed_string_allowed(bytes: usize, maximum: usize) -> bool {
    bytes <= maximum
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures typed_layout_add_rule(a, b, result)))]
pub fn typed_layout_add(a: usize, b: usize) -> Option<usize> {
    a.checked_add(b)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures typed_layout_mul_rule(a, b, result)))]
pub fn typed_layout_mul(a: usize, b: usize) -> Option<usize> {
    a.checked_mul(b)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures typed_growth_slots_rule(length, factor, result)))]
pub fn typed_growth_slots(length: usize, factor: usize) -> Option<usize> {
    if length == 0 {
        return Some(0);
    }
    let expanded = length.checked_mul(factor)?;
    Some(if expanded < 4 { 4 } else { expanded })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures typed_peak_rule(a, b, result)))]
pub fn typed_peak(a: usize, b: usize) -> usize {
    if a >= b { a } else { b }
}
