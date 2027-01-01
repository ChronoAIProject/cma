//! Decisions over the original managed context inputs.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relocation_policy_spec.rs");

// Rule — Require the exact original relative instructions path before decoding any file bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures instruction_path_rule(observed, expected, result)))]
pub fn instruction_path(observed: &str, expected: &str) -> bool {
    observed == expected
}

// Rule — Admit at most 32 KiB of instructions and its exact base64 upper bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_read_bound_rule(size, encoded, result)))]
pub fn file_read_bound(size: u64, encoded: usize) -> bool {
    size <= 32 * 1024 && encoded <= 43_692
}

// Rule — Require the verified decoded instructions bytes in their exact original order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_instructions_rule(actual, expected, result)))]
pub fn same_instructions(actual: &[u8], expected: &[u8]) -> bool {
    actual == expected
}

// Rule — Reserve the re-prefixed Home and worst-case UTF-8 JSON fields with checked lengths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures goal_input_capacity_rule(home, session, result)))]
pub fn goal_input_capacity(home: usize, session: usize) -> Option<(usize, usize)> {
    let home = home.checked_add(6)?;
    let bytes = home.checked_add(session)?.checked_mul(6)?.checked_add(24)?;
    Some((home, bytes))
}

// Rule — Reserve precisely the path and fixed instructions filename without wrapping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures instruction_capacity_rule(bytes, result)))]
pub fn instruction_capacity(bytes: usize) -> Option<usize> {
    bytes.checked_add(10)
}
