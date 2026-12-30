#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    Inspect,
    Steer,
    OtherCommand,
}

// Rule — Inspection and steering consult only a running turn representable as a BSON Int64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_turn_rule(lookup, active, result)))]
pub fn running_turn(lookup: Lookup, active: Option<u64>) -> Option<i64> {
    if matches!(lookup, Lookup::OtherCommand) {
        return None;
    }
    match active {
        Some(turn) if turn <= i64::MAX as u64 => Some(turn as i64),
        _ => None,
    }
}

// Rule — A matching prefix ends exactly where the grant begins, including an empty grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_authority_prefix_rule(authority@, prefix@, result)))]
pub fn prefix_end(authority: &[u8], prefix: &[u8]) -> Option<usize> {
    if authority.len() < prefix.len() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix.len() <= authority.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] authority@[i] == prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if authority[index] != prefix[index] {
            return None;
        }
        index += 1;
    }
    Some(index)
}
