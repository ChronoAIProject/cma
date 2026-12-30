#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("update_quiescence_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. Only the exact executing Sandbox update can quiesce the original runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admits_update_quiescence_rule(sandbox_resource, observed_sandbox, claimed_sandbox, update, executing, same_lease, result)))]
pub fn admits_update_quiescence(
    sandbox_resource: bool,
    observed_sandbox: &str,
    claimed_sandbox: &str,
    update: bool,
    executing: bool,
    same_lease: bool,
) -> bool {
    sandbox_resource && observed_sandbox == claimed_sandbox && update && executing && same_lease
}
