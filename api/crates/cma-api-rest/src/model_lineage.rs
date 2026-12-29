//! Identity of an Agent model lookup across its asynchronous provider probe.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_lineage_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ModelLineage<'a> {
    pub agent: &'a str,
    pub agent_created: &'a str,
    pub worktree: &'a str,
    pub creation_worktree: &'a str,
    pub workspace: &'a str,
    pub workspace_created: &'a str,
    pub sandbox: &'a str,
    pub sandbox_created: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures model_lineage_rule(
    before, after, unchanged_credentials, result
)))]
pub fn same_model_lineage(
    before: ModelLineage<'_>,
    after: ModelLineage<'_>,
    unchanged_credentials: bool,
) -> bool {
    unchanged_credentials
        && before.agent == after.agent
        && before.agent_created == after.agent_created
        && before.worktree == after.worktree
        && before.creation_worktree == after.creation_worktree
        && before.workspace == after.workspace
        && before.workspace_created == after.workspace_created
        && before.sandbox == after.sandbox
        && before.sandbox_created == after.sandbox_created
        && before.owner == after.owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ModelAvailability {
    Hidden,
    ReadOnly,
    Probe,
}

/// Enforce the visibility gate independently of runtime probe eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures availability_rule(
    deleted, retiring, live_agent, active_sandbox, capturing, result
)))]
pub fn model_availability(
    deleted: bool,
    retiring: bool,
    live_agent: bool,
    active_sandbox: bool,
    capturing: bool,
) -> ModelAvailability {
    if deleted || retiring {
        ModelAvailability::Hidden
    } else if live_agent && active_sandbox && !capturing {
        ModelAvailability::Probe
    } else {
        ModelAvailability::ReadOnly
    }
}
