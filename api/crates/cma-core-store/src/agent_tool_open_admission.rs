//! Joined authorization of Tool Open, runtime identity, and restart settlement.

use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};

use crate::{
    agent_tool_open_identity::{
        tool_open_conversation, tool_open_generation, tool_open_origin, tool_open_settlement,
        tool_open_workspace, OpenSettlement,
    },
    restart_ready_custody::{
        retained_runtime_binding_matches, retained_runtime_home_matches, RetainedRuntime,
    },
    rules::lower_hex_64,
    startup_open_rules::startup_runtime_provenance,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_tool_open_admission_spec.rs");

/// Check the attached options only after the request digest has been validated.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires
        digest_matches ==> read_options.requires(()),
        forall |options: T| digest_matches && #[trigger] read_options.ensures((), options)
            ==> same_options.requires((requested_options, options)),
    ensures tool_open_options_rule(digest_matches, requested_options, read_options, same_options, requested_conversation, observed_conversation, allowed)
))]
pub fn tool_open_options_match<'a, T>(
    digest_matches: bool,
    requested_options: &'a T,
    read_options: impl FnOnce() -> T,
    same_options: impl FnOnce(&'a T, T) -> bool,
    requested_conversation: Option<&str>,
    observed_conversation: Option<&str>,
) -> bool {
    digest_matches
        && same_options(requested_options, read_options())
        && tool_open_conversation(requested_conversation, observed_conversation)
}

/// Publication needs a matching Open and a present generation in both records.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires open_matches ==> tool_open_generations_ready(read_generations),
    ensures tool_open_publication_rule(open_matches, read_generations, allowed)
))]
pub fn tool_open_is_published(
    open_matches: bool,
    read_generations: impl FnOnce() -> (Option<u64>, Option<u64>),
) -> bool {
    if !open_matches {
        return false;
    }
    let (agent, sandbox) = read_generations();
    tool_open_generation(agent, sandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenQualification<'a> {
    pub lineage_valid: bool,
    pub stop_requested: bool,
    pub workspace_status: Option<WorkspaceStatus>,
    pub sandbox_status: SandboxStatus,
    pub originating_fence: u64,
    pub write_fence: u64,
    pub effect_id: &'a [u8],
    pub request_digest: &'a [u8],
}

/// Qualify the original Agent with current parents, matching runtime and exact Open evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires tool_open_parents_ready(facts) ==> runtime_matches.requires(()),
    ensures tool_open_agent_qualification_rule(facts, runtime_matches, allowed)
))]
pub fn tool_open_agent_qualified(
    facts: OpenQualification<'_>,
    runtime_matches: impl FnOnce() -> bool,
) -> bool {
    facts.lineage_valid
        && !facts.stop_requested
        && matches!(facts.workspace_status, Some(WorkspaceStatus::Ready))
        && matches!(facts.sandbox_status, SandboxStatus::Active)
        && runtime_matches()
        && tool_open_origin(facts.originating_fence, facts.write_fence)
        && lower_hex_64(facts.effect_id)
        && lower_hex_64(facts.request_digest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedOpenRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

/// Verify Workspace and boot custody before asking the Home codec for its identity.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires
        tool_open_workspace_bound(expected_workspace, observed_workspace) ==> read_runtime.requires(()),
        forall |runtime: Option<ObservedOpenRuntime<'a>>|
            tool_open_workspace_bound(expected_workspace, observed_workspace)
                && #[trigger] read_runtime.ensures((), runtime)
                && tool_open_runtime_binding_valid(retained, runtime)
                ==> read_home.requires(()),
    ensures tool_open_runtime_custody_rule(expected_workspace, observed_workspace, retained, expected_home, read_runtime, read_home, allowed)
))]
pub fn tool_open_runtime_matches<'a>(
    expected_workspace: Option<&str>,
    observed_workspace: Option<&str>,
    retained: RetainedRuntime<'_>,
    expected_home: &str,
    read_runtime: impl FnOnce() -> Option<ObservedOpenRuntime<'a>>,
    read_home: impl FnOnce() -> Option<String>,
) -> bool {
    if !tool_open_workspace(expected_workspace, observed_workspace) {
        return false;
    }
    let Some(runtime) = read_runtime() else {
        return false;
    };
    if !retained_runtime_binding_matches(retained, runtime.sandbox, runtime.generation, runtime.boot) {
        return false;
    }
    let Some(boot) = runtime.boot else {
        return false;
    };
    if startup_runtime_provenance(runtime.generation, boot.as_bytes()).is_none() {
        return false;
    }
    match read_home() {
        Some(home) => retained_runtime_home_matches(expected_home, Some(home.as_str())),
        None => false,
    }
}

/// The exact active operation and settled write fence authorize restart readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        tool_open_lease_operation(lease_operation, operation) ==> read_settlement.requires(()),
        forall |settled: OpenSettlement<'a>| tool_open_lease_operation(lease_operation, operation)
            && #[trigger] read_settlement.ensures((), settled)
            && tool_open_settlement_bound(settled, operation, write_fence, revision)
            ==> read_dispatch.requires(()),
        forall |settled: OpenSettlement<'a>| tool_open_lease_operation(lease_operation, operation)
            && #[trigger] read_settlement.ensures((), settled)
            && tool_open_settlement_bound(settled, operation, write_fence, revision)
            && tool_open_dispatch_confirmed(read_dispatch) ==> read_finality.requires(()),
    ensures tool_open_restart_settlement_rule(lease_operation, operation, write_fence, revision, read_settlement, read_dispatch, read_finality, result)
))]
pub fn tool_open_restart_settled<'a, E>(
    lease_operation: Option<&str>,
    operation: &str,
    write_fence: u64,
    revision: u64,
    read_settlement: impl FnOnce() -> OpenSettlement<'a>,
    read_dispatch: impl FnOnce() -> Result<bool, E>,
    read_finality: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    if !matches!(lease_operation, Some(observed) if observed == operation)
        || !tool_open_settlement(read_settlement(), operation, write_fence, revision)
    {
        return Ok(false);
    }
    if !read_dispatch()? {
        return Ok(false);
    }
    read_finality()
}
