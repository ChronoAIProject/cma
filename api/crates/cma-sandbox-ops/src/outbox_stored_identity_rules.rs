//! The deterministic envelope must retain its exact stored key and shard.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_stored_identity_rules_spec.rs");

// Rule — Continue reading the envelope only after the observed debt key matches the complete expected key.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_debt_key_matches_rule(observed, expected, matches)))]
pub fn stored_debt_key_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

// Rule — Read the attempt count only after the stored shard matches the Sandbox's assigned shard.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_debt_shard_matches_rule(stored, assigned, matches)))]
pub fn stored_debt_shard_matches(stored: i64, assigned: i64) -> bool {
    stored == assigned
}
