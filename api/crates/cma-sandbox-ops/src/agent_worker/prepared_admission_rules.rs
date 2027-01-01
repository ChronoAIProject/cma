#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_admission_rules_spec.rs");

/// Rule — The lock and Store read belong to the Agent named by the owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_owner_agent_rule(owner, target, result)))]
pub fn prepared_owner_agent_matches(owner: &str, target: &str) -> bool {
    owner == target
}

/// Rule — Defer immediate attachment while either absolute operation needs replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_attachment_deferred_rule(managed, settings, result)))]
pub fn prepared_attachment_deferred(managed: bool, settings: bool) -> bool {
    managed || settings
}
