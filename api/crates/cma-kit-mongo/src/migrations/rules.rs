//! Decisions over decoded durable migration records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Select the first exact migration ID in catalog order.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures migration_position_rule(ids, requested, found)))]
pub fn migration_position(ids: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] ids@[i]@ != requested@,
        decreases ids.len() - index
    ))]
    while index < ids.len() {
        if ids[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — Compare supplied and expected checksums exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures checksum_matches_rule(supplied, expected, matches)))]
pub fn checksum_matches(supplied: &str, expected: &str) -> bool {
    supplied == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Receipt {
    Missing,
    Text,
    Invalid,
}

/// Rule — Unfinished manifests require no receipt and completed manifests require a text receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_state_rule(completed, receipt, result)))]
pub fn completion_state(completed: Option<bool>, receipt: Receipt) -> Result<bool, &'static str> {
    match (completed, receipt) {
        (None, _) => Err("migration completion malformed"),
        (Some(false), Receipt::Missing) => Ok(false),
        (Some(true), Receipt::Text) => Ok(true),
        _ => Err("migration completion receipt missing or premature"),
    }
}

/// Rule — An abort may follow only its immediately preceding fence without overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures next_fence_matches_rule(previous, claimed, valid)))]
pub fn next_fence_matches(previous: i64, claimed: i64) -> bool {
    previous != i64::MAX && previous + 1 == claimed
}

/// Rule — Only an update of one matching row confirms authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_one_match_rule(count, refusal, result)))]
pub fn require_one_match<E>(count: u64, refusal: E) -> Result<(), E> {
    if count == 1 {
        Ok(())
    } else {
        Err(refusal)
    }
}

/// Rule — Completed attempts require a count and every reported count is within the admitted bound.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures effect_count_rule(completed, count, max, valid)))]
pub fn effect_count_valid(completed: bool, count: Option<i64>, max: i64) -> bool {
    match count {
        Some(value) => 0 <= value && value <= max,
        None => !completed,
    }
}

/// Rule — Collection bootstrap can continue only on a command error for an existing namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures existing_namespace_rule(command_code, allowed)))]
pub fn existing_namespace(command_code: Option<i32>) -> bool {
    command_code == Some(48)
}
