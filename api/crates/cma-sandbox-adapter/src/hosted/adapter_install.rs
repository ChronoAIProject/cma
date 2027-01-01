//! Run a numbered bootstrap only after reading its original retained target.
use super::{
    adapter::{command_receipts, mutation_receipt, Refusal},
    adapter_workspace::validate_published_workspace,
};
use cma_runtime_wire::wire::v4::*;
use std::future::Future;

// formal: blocked — Match provider preparation to the original operation and install plan. | Provider future and digest observer | mutation_receipt matches the exact request and prepared_install validates its receipts. | hosted_prepared_bootstrap_replays_without_credentials_or_workspace
pub async fn bootstrap_prepared<E: From<Refusal>>(
    request: &BootstrapPreparedRuntimeRequest,
    target: impl Future<Output = Result<(), E>>,
    dispatch: impl AsyncFnOnce() -> Result<BootstrapPreparedRuntimeResponse, E>,
    prepared_install: impl FnOnce(&CommandPlan, &BootstrapPreparedRuntimeReceipt) -> bool,
) -> Result<BootstrapPreparedRuntimeResponse, E> {
    target.await?;
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    if !prepared_install(&request.request.install, &response.receipt) {
        return Err(Refusal::Rejected(
            "runtime returned mismatched prepared installation evidence",
        )
        .into());
    }
    Ok(response)
}

// formal: blocked — Verify the original retained Home before sending bootstrap. | Runtime transport and std::path join | Compare the checked identity, workspace and command receipts before publication. | v4_hosted_records_reopen_before_workspace_initialization
pub async fn bootstrap<Home: AsRef<str>, E: From<Refusal>>(
    request: &BootstrapRuntimeRequest,
    home: impl Future<Output = Result<Home, E>>,
    dispatch: impl AsyncFnOnce() -> Result<BootstrapRuntimeResponse, E>,
    invalid_receipt: impl FnOnce(),
) -> Result<BootstrapRuntimeResponse, E> {
    let home = home.await?;
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    validate_published_workspace(
        home.as_ref(),
        &request.request.default_workspace,
        &response.receipt.default_workspace,
        invalid_receipt,
    )?;
    command_receipts(
        &response.receipt.install_commands,
        request.request.install.commands.len(),
    )?;
    Ok(response)
}
