//! Validate the original proof used to adopt a pre-initialized Workspace.

use crate::workspace::rules::valid_hex;
use cma_runtime_wire::{
    wire::v4::{InitializeWorkspacePayload, InitializeWorkspaceReceipt},
    workspace::{WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource},
};
use cma_sandbox_domain::runtime_binding::{same_runtime_binding, RuntimeBinding};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_workspace_proof_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedWorkspaceInputs<'a, W, P> {
    MissingWorkspace,
    MissingPlan,
    Original(&'a W, &'a P),
}

// Rule — Require one Workspace before requiring one plan and return the original pair.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_inputs_result(workspaces, plans, result),
))]
pub fn prepared_workspace_inputs<'a, W, P>(
    workspaces: &'a [W],
    plans: &'a [P],
) -> PreparedWorkspaceInputs<'a, W, P> {
    if workspaces.len() != 1 {
        return PreparedWorkspaceInputs::MissingWorkspace;
    }
    if plans.len() != 1 {
        return PreparedWorkspaceInputs::MissingPlan;
    }
    PreparedWorkspaceInputs::Original(&workspaces[0], &plans[0])
}

// Rule — Accept only the original empty default directory profile.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_default_result(profile_name, directory, command_count, result),
))]
pub fn prepared_workspace_default(
    profile_name: &str,
    directory: Option<&str>,
    command_count: usize,
) -> bool {
    profile_name == "workspace"
        && matches!(directory, Some(name) if name == "workspace")
        && command_count == 0
}

// Rule — Version one carries no initialization transcript and version two carries one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_version_result(version, has_initialization, result),
))]
pub fn prepared_workspace_version(version: u16, has_initialization: bool) -> bool {
    (version == 1 && !has_initialization) || (version == 2 && has_initialization)
}

// Rule — Match the observed plan digest and every coordinate of the original Runtime binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_binding_result(recorded_digest, observed_digest, recorded, observed, result),
))]
pub fn prepared_workspace_binding_matches(
    recorded_digest: &str,
    observed_digest: &str,
    recorded: &RuntimeBinding,
    observed: Option<&RuntimeBinding>,
) -> bool {
    recorded_digest == observed_digest
        && match observed {
            Some(observed) => same_runtime_binding(recorded, observed),
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedWorkspaceReceipt<'a> {
    pub operation: &'a str,
    pub digest: &'a str,
    pub workspace: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub commit: &'a str,
    pub source_commit: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedWorkspaceSetupReceipt<'a> {
    pub operation: &'a str,
    pub digest: &'a str,
    pub workspace: &'a str,
    pub command_count: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedWorkspaceStored<'a> {
    pub released: bool,
    pub native: Option<(bool, bool)>,
    pub commit: Option<&'a str>,
    pub setup_ready: bool,
}

// Rule — Require the retained runtime boot and live Home Claim, then match the complete prepare and optional empty setup evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_receipts_result(binding, stored, prepare, setup, receipt, setup_receipt, result),
))]
pub fn prepared_workspace_receipts_match(
    binding: &RuntimeBinding,
    stored: PreparedWorkspaceStored<'_>,
    prepare: &WorkspaceRequest,
    setup: &WorkspaceSetupRequest,
    receipt: PreparedWorkspaceReceipt<'_>,
    setup_receipt: Option<PreparedWorkspaceSetupReceipt<'_>>,
) -> bool {
    binding.boot_id.is_some()
        && !stored.released
        && matches!(stored.native, Some((false, true)))
        && receipt.operation == prepare.operation_id.as_str()
        && receipt.digest == prepare.request_sha256.as_str()
        && receipt.workspace == prepare.workspace_id.as_str()
        && receipt.name == prepare.name.as_str()
        && receipt.path == "/home/cma/workspace"
        && matches!(stored.commit, Some(commit) if commit == receipt.commit)
        && valid_hex(receipt.commit, true)
        && match setup_receipt {
            None => !stored.setup_ready,
            Some(receipt) => {
                stored.setup_ready
                    && receipt.operation == setup.operation_id.as_str()
                    && receipt.digest == setup.request_sha256.as_str()
                    && receipt.workspace == setup.workspace_id.as_str()
                    && receipt.command_count == 0
            }
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedWorkspaceInitialization<'a> {
    pub originating_fence: u64,
    pub request_fence: u64,
    pub response_fence: u64,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub workspace: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREPARED_WORKSPACE_ORIGIN_FENCE: u64 = 1;

// Rule — Bind the retained initialization request and response to the original empty Workspace and receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_initialization_result(authority, sandbox, home, operation, runtime, payload, response, prepare, setup, result),
))]
pub fn prepared_workspace_initialization_matches(
    authority: PreparedWorkspaceInitialization<'_>,
    sandbox: &str,
    home: &str,
    operation: &str,
    runtime: &RuntimeBinding,
    payload: &InitializeWorkspacePayload,
    response: &InitializeWorkspaceReceipt,
    prepare: &WorkspaceRequest,
    setup: &WorkspaceSetupRequest,
) -> bool {
    let sent = &payload.workspace;
    let received = &response.workspace;
    authority.originating_fence == PREPARED_WORKSPACE_ORIGIN_FENCE
        && authority.request_fence >= PREPARED_WORKSPACE_ORIGIN_FENCE
        && authority.sandbox == sandbox
        && runtime.provision_generation == Some(authority.generation)
        && authority.generation != 0
        && runtime.valid_boot_id()
        && matches!(runtime.boot_id.as_deref(), Some(boot) if boot == authority.boot)
        && authority.home == home
        && authority.workspace.is_none()
        && payload.rt_op_id.as_str() == operation
        && sent.workspace_id.as_str() == prepare.workspace_id.as_str()
        && sent.name.as_str() == prepare.name.as_str()
        && matches!(&sent.source, WorkspaceSource::Init)
        && matches!(&prepare.source, WorkspaceSource::Init)
        && sent.clone_depth == prepare.clone_depth
        && sent.repository_connection_id.is_none()
        && payload.setup.commands.is_empty()
        && setup.commands.is_empty()
        && payload.setup.timeout_seconds == setup.timeout_seconds
        && payload.setup.total_timeout_seconds == setup.total_timeout_seconds
        && payload.setup.output_limit_bytes == setup.output_limit_bytes
        && authority.response_fence == authority.request_fence
        && response.rt_op_id.as_str() == payload.rt_op_id.as_str()
        && received.workspace_id.as_str() == prepare.workspace_id.as_str()
        && received.name.as_str() == prepare.name.as_str()
        && received.source_commit.is_none()
        && response.setup_commands.is_empty()
}

// Rule — An initialized proof must reproduce the exact prepare and empty setup receipts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_workspace_reproduced_result(prepare, setup, expected_prepare, expected_setup, result),
))]
pub fn prepared_workspace_reproduced_receipts(
    prepare: PreparedWorkspaceReceipt<'_>,
    setup: Option<PreparedWorkspaceSetupReceipt<'_>>,
    expected_prepare: PreparedWorkspaceReceipt<'_>,
    expected_setup: PreparedWorkspaceSetupReceipt<'_>,
) -> bool {
    prepare.operation == expected_prepare.operation
        && prepare.digest == expected_prepare.digest
        && prepare.workspace == expected_prepare.workspace
        && prepare.name == expected_prepare.name
        && prepare.path == expected_prepare.path
        && prepare.commit == expected_prepare.commit
        && match (prepare.source_commit, expected_prepare.source_commit) {
            (None, None) => true,
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
        && match setup {
            None => false,
            Some(setup) => {
                setup.operation == expected_setup.operation
                    && setup.digest == expected_setup.digest
                    && setup.workspace == expected_setup.workspace
                    && setup.command_count == 0
                    && expected_setup.command_count == 0
            }
        }
}

// Rule — Compare both complete original profiles before inspecting the original Home pair.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepared_workspace_snapshot_answers(actual, expected, sandbox_eq, workspace_eq, home_eq),
    ensures prepared_workspace_snapshot_result(actual, expected, sandbox_eq, workspace_eq, home_eq, result),
))]
pub fn prepared_workspace_snapshot_matches<
    'a, S, W, H,
    FS: FnOnce(&'a S, &'a S) -> bool,
    FW: FnOnce(&'a W, &'a W) -> bool,
    FH: FnOnce(Option<&'a H>, Option<&'a H>) -> bool,
>(
    actual: (&'a S, &'a W, Option<&'a H>),
    expected: (&'a S, &'a W, Option<&'a H>),
    sandbox_eq: FS,
    workspace_eq: FW,
    home_eq: FH,
) -> bool {
    sandbox_eq(actual.0, expected.0)
        && workspace_eq(actual.1, expected.1)
        && home_eq(actual.2, expected.2)
}

// Rule — Require the original Runtime, Home and receipts before running optional initialization.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepared_workspace_validation_answers(binding, home, receipts),
    ensures prepared_workspace_validation_result(binding, home, receipts, initialization, result),
))]
pub fn prepared_workspace_validation<'a, I, H: FnOnce() -> bool, R: FnOnce() -> bool>(
    binding: bool,
    home: H,
    receipts: R,
    initialization: Option<&'a I>,
) -> PreparedWorkspaceValidation<'a, I> {
    if !binding || !home() || !receipts() {
        return PreparedWorkspaceValidation::Mismatch;
    }
    match initialization {
        Some(original) => PreparedWorkspaceValidation::ReadInitialization(original),
        None => PreparedWorkspaceValidation::Valid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedWorkspaceValidation<'a, I> {
    Mismatch,
    ReadInitialization(&'a I),
    Valid,
}
