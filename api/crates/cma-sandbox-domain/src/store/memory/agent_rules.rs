use crate::status::AgentStatus;
use crate::store::SandboxStoreError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_rules_spec.rs");

/// A fresh Agent has no installed skills, resolved material or recovery history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_agent_rule(resolved, installations, recoveries, result)))]
pub fn check_fresh_agent(
    resolved: bool,
    installations: usize,
    recoveries: usize,
) -> Result<(), SandboxStoreError> {
    if resolved || installations != 0 || recoveries != 0 {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// A deleted Agent releases its Worktree. All other statuses still reserve it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_worktree_rule(stored, requested, status, result)))]
pub fn agent_occupies_worktree(stored: &str, requested: &str, status: AgentStatus) -> bool {
    stored == requested && !matches!(status, AgentStatus::Deleted)
}

/// Include all of the owner's rows, including deleted Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_owner_rule(stored, requested, result)))]
pub fn agent_belongs_to_owner(stored: &str, requested: &str) -> bool {
    stored == requested
}

/// A foreign Sandbox is outside the scan, including its stored Agent key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_agent_row_rule(sandbox, parent, key, identity, result)))]
pub fn sandbox_agent_row(
    sandbox: &str,
    parent: &str,
    key: &str,
    identity: &str,
) -> Result<bool, &'static str> {
    if sandbox != parent {
        return Ok(false);
    }
    if key != identity {
        return Err("stored Agent key disagrees with its identity");
    }
    Ok(true)
}
