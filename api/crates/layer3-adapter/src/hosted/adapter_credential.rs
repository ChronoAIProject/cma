use super::exchange::require_mutation_receipt;
use super::HostedAdapter;
use crate::wire::v4::{RotateCredentialRequest, RotateCredentialResponse};
use crate::{AdapterError, RuntimeHandle};

impl HostedAdapter {
    pub(super) async fn rotate_credential_exact(
        &self,
        handle: &RuntimeHandle,
        request: &RotateCredentialRequest,
    ) -> crate::Result<RotateCredentialResponse> {
        self.verify_mutation_target(handle, request).await?;
        if let Some(route) = &request.request.credential.github_route {
            let status = self.inspect_mutation_receiver(handle, request).await?;
            if !status.exact_github_credential_route
                || (route.repository_scope.is_some() && !status.github_repository_scope)
            {
                return Err(AdapterError::Unsupported(
                    "runtime cannot enforce the bound credential route".into(),
                ));
            }
        }
        let response = self.backend.rotate_credential(handle, request).await?;
        require_mutation_receipt(
            request.authority_fence,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        if !response.receipt.installed {
            return Err(AdapterError::Rejected(
                "runtime did not install the bound credential".into(),
            ));
        }
        Ok(response)
    }
}
