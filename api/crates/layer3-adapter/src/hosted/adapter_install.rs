use super::exchange::require_mutation_receipt;
use super::workspace::validate_published_workspace;
use super::HostedAdapter;
use crate::hosted::reply::validate_command_receipts;
use crate::wire::v4::{BootstrapRuntimeRequest, BootstrapRuntimeResponse};
use crate::RuntimeHandle;

impl HostedAdapter {
    #[cfg(test)]
    pub(in crate::hosted) async fn bind_bootstrap_fixture(
        &self,
        handle: &RuntimeHandle,
        spec: &crate::SandboxSpec,
        generation: u64,
    ) -> crate::Result<String> {
        let request = self.deployment.render_runtime(spec, generation)?;
        let digest = crate::provider_request_digest(&request)?;
        let identity = crate::hosted::provider_request_identity(&request)?;
        self.attach_state(handle.clone(), spec, identity).await?;
        Ok(digest)
    }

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
