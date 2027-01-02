use cma_operation_runner::fenced_timeout::prepared_workspace_proof::*;
use cma_operation_runner::workspace::hex_result;
use cma_runtime_wire::{
    wire::v4::{InitializeWorkspacePayload, InitializeWorkspaceReceipt},
    workspace::{WorkspaceRequest, WorkspaceSetupRequest},
};
use cma_sandbox_domain::runtime_binding::{exact_runtime_binding_fields, runtime_boot_id_shape_rule, RuntimeBinding};
use vstd::prelude::*;

verus! {

pub fn check_prepared_workspace_inputs(workspaces: &[u64], plans: &[u64]) {
    let result = prepared_workspace_inputs(workspaces, plans);
    let ghost pair = result matches PreparedWorkspaceInputs::Original(w, p);
    assert((result is MissingWorkspace <==> workspaces@.len() != 1) && (result is MissingPlan <==> workspaces@.len() == 1 && plans@.len() != 1) && (pair <==> workspaces@.len() == 1 && plans@.len() == 1) && (result matches PreparedWorkspaceInputs::Original(w, p) ==> *w == workspaces@[0] && *p == plans@[0])); // checks prepared_workspace_inputs_result with prepared_workspace_proof_client::check_prepared_workspace_inputs in fenced_timeout::prepared_workspace_proof::default_workspace_requires_exact_shape_and_version
}

pub fn check_prepared_workspace_default(name: &str, directory: Option<&str>, commands: usize) {
    let result = prepared_workspace_default(name, directory, commands);
    assert(result == (name@ == "workspace"@ && (directory matches Some(value) && value@ == "workspace"@) && commands == 0)); // checks prepared_workspace_default_result with prepared_workspace_proof_client::check_prepared_workspace_default in fenced_timeout::prepared_workspace_proof::default_workspace_requires_exact_shape_and_version
}

pub fn check_prepared_workspace_version(version: u16, initialized: bool) {
    let result = prepared_workspace_version(version, initialized);
    assert(result == (if initialized { version == 2 } else { version == 1 })); // checks prepared_workspace_version_result with prepared_workspace_proof_client::check_prepared_workspace_version in fenced_timeout::prepared_workspace_proof::default_workspace_requires_exact_shape_and_version
}

pub fn check_prepared_workspace_binding(
    first: &str, second: &str, retained: &RuntimeBinding, current: Option<&RuntimeBinding>,
) {
    let result = prepared_workspace_binding_matches(first, second, retained, current);
    let ghost active = current matches Some(binding) && exact_runtime_binding_fields(retained) == exact_runtime_binding_fields(binding);
    assert(result == (active && first@ == second@)); // checks prepared_workspace_binding_result with prepared_workspace_proof_client::check_prepared_workspace_binding in fenced_timeout::prepared_workspace_proof::stored_workspace_checks_complete_binding_and_receipts
}

pub fn check_prepared_workspace_receipts(
    runtime: &RuntimeBinding, stored: PreparedWorkspaceStored<'_>, prepare: &WorkspaceRequest,
    setup: &WorkspaceSetupRequest, proof: PreparedWorkspaceReceipt<'_>, setup_proof: Option<PreparedWorkspaceSetupReceipt<'_>>,
) {
    let result = prepared_workspace_receipts_match(runtime, stored, prepare, setup, proof, setup_proof);
    let ghost native_live = stored.native matches Some((cleaned, claimed)) && !cleaned && claimed;
    let ghost exact_prepare = {
        &&& proof.name@ == prepare.name@ && proof.path@ == "/home/cma/workspace"@
        &&& proof.operation@ == prepare.operation_id@ && proof.digest@ == prepare.request_sha256@
        &&& proof.workspace@ == prepare.workspace_id@
        &&& (stored.commit matches Some(commit) && proof.commit@ == commit@)
        &&& hex_result(proof.commit, true, true)
    };
    let ghost exact_setup = if stored.setup_ready {
        setup_proof matches Some(value) && value.command_count == 0
            && value.operation@ == setup.operation_id@ && value.digest@ == setup.request_sha256@
            && value.workspace@ == setup.workspace_id@
    } else {
        setup_proof is None
    };
    assert(result == (runtime.boot_id is Some && !stored.released && native_live && exact_prepare && exact_setup)); // checks prepared_workspace_receipts_result with prepared_workspace_proof_client::check_prepared_workspace_receipts in fenced_timeout::prepared_workspace_proof::stored_workspace_checks_complete_binding_and_receipts
}

pub fn check_prepared_workspace_initialization(
    authority: PreparedWorkspaceInitialization<'_>, sandbox: &str, home: &str, operation: &str,
    runtime: &RuntimeBinding, payload: &InitializeWorkspacePayload, response: &InitializeWorkspaceReceipt,
    prepare: &WorkspaceRequest, setup: &WorkspaceSetupRequest,
) {
    let result = prepared_workspace_initialization_matches(authority, sandbox, home, operation, runtime, payload, response, prepare, setup);
    let ghost live_receiver = {
        &&& authority.originating_fence == 1 && authority.request_fence != 0
        &&& authority.sandbox@ == sandbox@ && authority.home@ == home@
        &&& authority.generation != 0 && runtime.provision_generation == Some(authority.generation)
        &&& (runtime.boot_id matches Some(boot) && authority.boot@ == boot@)
        &&& runtime_boot_id_shape_rule(runtime, true) && authority.workspace is None
    };
    let ghost sent = {
        &&& payload.rt_op_id@ == operation@
        &&& payload.workspace.workspace_id@ == prepare.workspace_id@
        &&& payload.workspace.name@ == prepare.name@
        &&& payload.workspace.clone_depth == prepare.clone_depth
        &&& payload.workspace.source is Init && prepare.source is Init
        &&& payload.workspace.repository_connection_id is None
        &&& payload.setup.commands@.len() == 0 && setup.commands@.len() == 0
        &&& payload.setup.timeout_seconds == setup.timeout_seconds
        &&& payload.setup.total_timeout_seconds == setup.total_timeout_seconds
        &&& payload.setup.output_limit_bytes == setup.output_limit_bytes
    };
    let ghost received = {
        &&& authority.response_fence == authority.request_fence
        &&& response.rt_op_id@ == payload.rt_op_id@
        &&& response.workspace.workspace_id@ == prepare.workspace_id@
        &&& response.workspace.name@ == prepare.name@
        &&& response.workspace.source_commit is None
        &&& response.setup_commands@.len() == 0
    };
    assert(result == (live_receiver && sent && received)); // checks prepared_workspace_initialization_result with prepared_workspace_proof_client::check_prepared_workspace_initialization in fenced_timeout::prepared_workspace_proof::initialization_binds_each_receiver_and_reply_coordinate
}

pub fn check_prepared_workspace_reproduced(
    prepare: PreparedWorkspaceReceipt<'_>, setup: Option<PreparedWorkspaceSetupReceipt<'_>>,
    expected: PreparedWorkspaceReceipt<'_>, expected_setup: PreparedWorkspaceSetupReceipt<'_>,
) {
    let result = prepared_workspace_reproduced_receipts(prepare, setup, expected, expected_setup);
    let ghost source_matches =
        (prepare.source_commit is None && expected.source_commit is None)
        || (prepare.source_commit matches Some(left) && expected.source_commit matches Some(right) && left@ == right@);
    let ghost exact_prepare = {
        &&& prepare.operation@ == expected.operation@ && prepare.digest@ == expected.digest@
        &&& prepare.workspace@ == expected.workspace@ && prepare.name@ == expected.name@
        &&& prepare.path@ == expected.path@ && prepare.commit@ == expected.commit@ && source_matches
    };
    let ghost exact_setup = setup matches Some(value) && value.command_count + expected_setup.command_count == 0
        && value.operation@ == expected_setup.operation@ && value.workspace@ == expected_setup.workspace@
        && value.digest@ == expected_setup.digest@;
    assert(result == (exact_prepare && exact_setup)); // checks prepared_workspace_reproduced_result with prepared_workspace_proof_client::check_prepared_workspace_reproduced in fenced_timeout::prepared_workspace_proof::initialization_binds_each_receiver_and_reply_coordinate
}

pub fn check_prepared_workspace_snapshot<'a>(
    actual: (&'a u64, &'a u16, Option<&'a u8>),
    expected: (&'a u64, &'a u16, Option<&'a u8>),
) {
    let sandbox_eq = |left: &u64, right: &u64| -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right };
    let workspace_eq = |left: &u16, right: &u16| -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right };
    let home_eq = |left: Option<&u8>, right: Option<&u8>| -> (same: bool)
        ensures same == (left == right)
    {
        match (left, right) {
            (Some(left), Some(right)) => *left == *right,
            (None, None) => true,
            _ => false,
        }
    };
    let result = prepared_workspace_snapshot_matches(actual, expected, sandbox_eq, workspace_eq, home_eq);
    assert(result == (*actual.0 == *expected.0 && *actual.1 == *expected.1 && actual.2 == expected.2)); // checks prepared_workspace_snapshot_result with prepared_workspace_proof_client::check_prepared_workspace_snapshot in fenced_timeout::prepared_workspace_proof::workspace_snapshots_compare_complete_pairs_in_order
}

proof fn prepared_workspace_snapshot_matches_has_one_answer<
    'a, S, W, H,
    FS: FnOnce(&'a S, &'a S) -> bool,
    FW: FnOnce(&'a W, &'a W) -> bool,
    FH: FnOnce(Option<&'a H>, Option<&'a H>) -> bool,
>(
    actual: (&'a S, &'a W, Option<&'a H>), expected: (&'a S, &'a W, Option<&'a H>),
    sandbox_eq: FS, workspace_eq: FW, home_eq: FH, one: bool, other: bool,
)
    requires
        prepared_workspace_snapshot_answers(actual, expected, sandbox_eq, workspace_eq, home_eq),
        prepared_workspace_snapshot_result(actual, expected, sandbox_eq, workspace_eq, home_eq, one),
        prepared_workspace_snapshot_result(actual, expected, sandbox_eq, workspace_eq, home_eq, other),
    ensures one == other,
{}

pub fn check_prepared_workspace_validation<'a>(
    binding: bool, exact_home: bool, exact_receipts: bool, original: Option<&'a u64>,
) {
    let home = || -> (same: bool) ensures same == exact_home { exact_home };
    let receipts = || -> (same: bool) ensures same == exact_receipts { exact_receipts };
    let result = prepared_workspace_validation(binding, home, receipts, original);
    let ghost accepted = binding && exact_home && exact_receipts;
    assert((result is Mismatch <==> !accepted) && (result is Valid <==> accepted && original is None) && ((result is ReadInitialization) <==> accepted && original is Some) && (result matches PreparedWorkspaceValidation::ReadInitialization(value) ==> original == Some(value))); // checks prepared_workspace_validation_result with prepared_workspace_proof_client::check_prepared_workspace_validation in fenced_timeout::prepared_workspace_proof::workspace_validation_reads_only_the_required_evidence
}

proof fn prepared_workspace_validation_has_one_answer<'a, I, H: FnOnce() -> bool, R: FnOnce() -> bool>(
    binding: bool, home: H, receipts: R, initialization: Option<&'a I>,
    one: PreparedWorkspaceValidation<'a, I>, other: PreparedWorkspaceValidation<'a, I>,
)
    requires
        prepared_workspace_validation_answers(binding, home, receipts),
        prepared_workspace_validation_result(binding, home, receipts, initialization, one),
        prepared_workspace_validation_result(binding, home, receipts, initialization, other),
    ensures one == other,
{}

}
