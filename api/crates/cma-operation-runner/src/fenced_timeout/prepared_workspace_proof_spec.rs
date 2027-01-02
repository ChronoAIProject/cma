use cma_sandbox_domain::runtime_binding::{exact_runtime_binding_fields, runtime_boot_id_shape_rule};

verus! {

pub open spec fn prepared_workspace_inputs_result<'a, W, P>(
    workspaces: &'a [W], plans: &'a [P], result: PreparedWorkspaceInputs<'a, W, P>,
) -> bool {
    &&& (result is MissingWorkspace <==> workspaces@.len() != 1)
    &&& (result is MissingPlan <==> workspaces@.len() == 1 && plans@.len() != 1)
    &&& (result matches PreparedWorkspaceInputs::Original(workspace, plan) ==> {
        workspaces@.len() == 1 && plans@.len() == 1 && *workspace == workspaces@[0] && *plan == plans@[0]
    })
}

pub open spec fn prepared_workspace_default_result(
    profile_name: &str, directory: Option<&str>, command_count: usize, result: bool,
) -> bool {
    result <==> profile_name@ == "workspace"@
        && (directory matches Some(name) && name@ == "workspace"@) && command_count == 0
}

pub open spec fn prepared_workspace_version_result(version: u16, has_initialization: bool, result: bool) -> bool {
    result <==> (version, has_initialization) == (1u16, false) || (version, has_initialization) == (2u16, true)
}

pub open spec fn prepared_workspace_binding_result(
    recorded_digest: &str, observed_digest: &str, recorded: &RuntimeBinding,
    observed: Option<&RuntimeBinding>, result: bool,
) -> bool {
    result <==> recorded_digest@ == observed_digest@
        && (observed matches Some(runtime) && exact_runtime_binding_fields(runtime) == exact_runtime_binding_fields(recorded))
}

pub open spec fn prepared_workspace_receipt_identity(receipt: PreparedWorkspaceReceipt<'_>)
    -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Option<Seq<char>>)
{
    (
        receipt.operation@, receipt.digest@, receipt.workspace@, receipt.name@, receipt.path@, receipt.commit@,
        match receipt.source_commit {
            Some(commit) => Some(commit@),
            None => None,
        },
    )
}

pub open spec fn prepared_workspace_setup_identity(receipt: PreparedWorkspaceSetupReceipt<'_>)
    -> (Seq<char>, Seq<char>, Seq<char>)
{
    (receipt.operation@, receipt.digest@, receipt.workspace@)
}

pub open spec fn prepared_workspace_receipts_result(
    binding: &RuntimeBinding, stored: PreparedWorkspaceStored<'_>,
    prepare: &WorkspaceRequest, setup: &WorkspaceSetupRequest,
    receipt: PreparedWorkspaceReceipt<'_>, setup_receipt: Option<PreparedWorkspaceSetupReceipt<'_>>,
    result: bool,
) -> bool {
    let expected_commit = stored.commit matches Some(commit) && commit@ == receipt.commit@;
    let setup_matches =
        (setup_receipt is None && !stored.setup_ready)
        || (setup_receipt matches Some(actual) && stored.setup_ready && actual.command_count == 0
            && prepared_workspace_setup_identity(actual) == (setup.operation_id@, setup.request_sha256@, setup.workspace_id@));
    result <==> {
        &&& binding.boot_id is Some && !stored.released && stored.native == Some((false, true))
        &&& (receipt.operation@, receipt.digest@, receipt.workspace@, receipt.name@, receipt.path@)
            == (prepare.operation_id@, prepare.request_sha256@, prepare.workspace_id@, prepare.name@, "/home/cma/workspace"@)
        &&& expected_commit && crate::workspace::hex_result(receipt.commit, true, true)
        &&& setup_matches
    }
}

pub open spec fn prepared_workspace_initialization_result(
    authority: PreparedWorkspaceInitialization<'_>, sandbox: &str, home: &str, operation: &str,
    runtime: &RuntimeBinding, payload: &InitializeWorkspacePayload, response: &InitializeWorkspaceReceipt,
    prepare: &WorkspaceRequest, setup: &WorkspaceSetupRequest, result: bool,
) -> bool {
    let boot_matches = runtime.boot_id matches Some(boot) && boot@ == authority.boot@;
    let sent = &payload.workspace;
    let received = &response.workspace;
    result <==> {
        &&& authority.originating_fence == PREPARED_WORKSPACE_ORIGIN_FENCE
        &&& authority.request_fence >= authority.originating_fence
        &&& authority.sandbox@ == sandbox@
        &&& authority.generation > 0 && runtime.provision_generation == Some(authority.generation)
        &&& boot_matches && runtime_boot_id_shape_rule(runtime, true)
        &&& authority.home@ == home@ && authority.workspace is None
        &&& payload.rt_op_id@ == operation@
        &&& (sent.workspace_id@, sent.name@, sent.clone_depth) == (prepare.workspace_id@, prepare.name@, prepare.clone_depth)
        &&& sent.source is Init && prepare.source is Init && sent.repository_connection_id is None
        &&& payload.setup.commands@.len() == 0 && setup.commands@.len() == 0
        &&& (payload.setup.timeout_seconds, payload.setup.total_timeout_seconds, payload.setup.output_limit_bytes)
            == (setup.timeout_seconds, setup.total_timeout_seconds, setup.output_limit_bytes)
        &&& authority.response_fence == authority.request_fence
        &&& response.rt_op_id@ == operation@
        &&& (received.workspace_id@, received.name@) == (sent.workspace_id@, sent.name@)
        &&& received.source_commit is None && response.setup_commands@.len() == 0
    }
}

pub open spec fn prepared_workspace_reproduced_result(
    prepare: PreparedWorkspaceReceipt<'_>, setup: Option<PreparedWorkspaceSetupReceipt<'_>>,
    expected_prepare: PreparedWorkspaceReceipt<'_>, expected_setup: PreparedWorkspaceSetupReceipt<'_>,
    result: bool,
) -> bool {
    result <==> prepared_workspace_receipt_identity(prepare) == prepared_workspace_receipt_identity(expected_prepare)
        && (setup matches Some(actual) && actual.command_count == 0 && expected_setup.command_count == 0
            && prepared_workspace_setup_identity(actual) == prepared_workspace_setup_identity(expected_setup))
}

#[verifier::prophetic]
pub open spec fn prepared_profile_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    first: &'a T, second: &'a T, compare: F,
) -> bool {
    compare.requires((first, second))
        && (compare.ensures((first, second), true) <==> !compare.ensures((first, second), false))
}

#[verifier::prophetic]
pub open spec fn prepared_workspace_snapshot_answers<
    'a, S, W, H,
    FS: FnOnce(&'a S, &'a S) -> bool,
    FW: FnOnce(&'a W, &'a W) -> bool,
    FH: FnOnce(Option<&'a H>, Option<&'a H>) -> bool,
>(
    actual: (&'a S, &'a W, Option<&'a H>), expected: (&'a S, &'a W, Option<&'a H>),
    sandbox_eq: FS, workspace_eq: FW, home_eq: FH,
) -> bool {
    &&& prepared_profile_answer(actual.0, expected.0, sandbox_eq)
    &&& (sandbox_eq.ensures((actual.0, expected.0), true) ==> prepared_profile_answer(actual.1, expected.1, workspace_eq))
    &&& (sandbox_eq.ensures((actual.0, expected.0), true) && workspace_eq.ensures((actual.1, expected.1), true) ==> {
        let args = (actual.2, expected.2);
        home_eq.requires(args) && (home_eq.ensures(args, true) <==> !home_eq.ensures(args, false))
    })
}

#[verifier::prophetic]
pub open spec fn prepared_workspace_snapshot_result<
    'a, S, W, H,
    FS: FnOnce(&'a S, &'a S) -> bool,
    FW: FnOnce(&'a W, &'a W) -> bool,
    FH: FnOnce(Option<&'a H>, Option<&'a H>) -> bool,
>(
    actual: (&'a S, &'a W, Option<&'a H>), expected: (&'a S, &'a W, Option<&'a H>),
    sandbox_eq: FS, workspace_eq: FW, home_eq: FH, result: bool,
) -> bool {
    result <==> sandbox_eq.ensures((actual.0, expected.0), true)
        && workspace_eq.ensures((actual.1, expected.1), true)
        && home_eq.ensures((actual.2, expected.2), true)
}

#[verifier::prophetic]
pub open spec fn prepared_workspace_validation_answers<H: FnOnce() -> bool, R: FnOnce() -> bool>(
    binding: bool, home: H, receipts: R,
) -> bool {
    &&& (binding ==> home.requires(()) && (home.ensures((), true) <==> !home.ensures((), false)))
    &&& (binding && home.ensures((), true)
        ==> receipts.requires(()) && (receipts.ensures((), true) <==> !receipts.ensures((), false)))
}

#[verifier::prophetic]
pub open spec fn prepared_workspace_validation_result<'a, I, H: FnOnce() -> bool, R: FnOnce() -> bool>(
    binding: bool, home: H, receipts: R, initialization: Option<&'a I>, result: PreparedWorkspaceValidation<'a, I>,
) -> bool {
    let matches = binding && home.ensures((), true) && receipts.ensures((), true);
    &&& (result is Mismatch <==> !matches)
    &&& (result is Valid <==> matches && initialization is None)
    &&& (result matches PreparedWorkspaceValidation::ReadInitialization(original)
        ==> matches && initialization == Some(original))
}

}
