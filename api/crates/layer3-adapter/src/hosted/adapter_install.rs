use super::exchange::require_mutation_receipt;
use super::workspace::validate_published_workspace;
use super::HostedAdapter;
use crate::hosted::reply::validate_command_receipts;
use crate::wire::v4::{BootstrapRuntimeRequest, BootstrapRuntimeResponse};
use crate::RuntimeHandle;

impl HostedAdapter {
    pub(super) async fn bootstrap_exact(
        &self,
        handle: &RuntimeHandle,
        request: &BootstrapRuntimeRequest,
    ) -> crate::Result<BootstrapRuntimeResponse> {
        let state = self.verify_mutation_target(handle, request).await?;
        let response = self.backend.bootstrap_runtime(handle, request).await?;
        require_mutation_receipt(
            request.authority_fence,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        validate_published_workspace(
            &state.home_directory,
            &request.request.default_workspace,
            &response.receipt.default_workspace,
        )?;
        validate_command_receipts(
            &response.receipt.install_commands,
            request.request.install.commands.len(),
        )?;
        Ok(response)
    }
}
