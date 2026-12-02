use super::exchange::require_mutation_receipt;
use super::workspace::validate_published_workspace;
use super::HostedAdapter;
use crate::hosted::control_correlation::prepared_install_evidence_matches;
use crate::hosted::reply::validate_command_receipts;
use crate::wire::v4::{
    BootstrapPreparedRuntimeRequest, BootstrapPreparedRuntimeResponse, BootstrapRuntimeRequest,
    BootstrapRuntimeResponse,
};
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

    pub(super) async fn bootstrap_prepared_exact(
        &self,
        handle: &RuntimeHandle,
        request: &BootstrapPreparedRuntimeRequest,
    ) -> crate::Result<BootstrapPreparedRuntimeResponse> {
        self.verify_mutation_target(handle, request).await?;
        let response = self
            .backend
            .bootstrap_prepared_runtime(handle, request)
            .await?;
        require_mutation_receipt(
            request.authority_fence,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        if !prepared_install_evidence_matches(&request.request.install, &response.receipt) {
            return Err(crate::AdapterError::Rejected(
                "runtime returned mismatched prepared installation evidence".into(),
            ));
        }
        Ok(response)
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

#[cfg(test)]
mod tests {
    use crate::hosted::memory::lifecycle_tests::{envelope, fixture};
    use crate::wire::v4::{BootstrapPreparedRuntimePayload, CommandPlan};
    use crate::{AdapterError, SandboxAdapter};

    #[tokio::test]
    async fn hosted_prepared_bootstrap_replays_without_credentials_or_workspace() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let mut request = envelope(
            &receiver,
            None,
            1,
            BootstrapPreparedRuntimePayload {
                rt_op_id: "a".repeat(64),
                install: CommandPlan {
                    commands: vec!["true".into()],
                    timeout_seconds: 1,
                    total_timeout_seconds: 2,
                    output_limit_bytes: 1_024,
                },
            },
        );
        backend.corrupt_next_install_receipt();
        assert_eq!(
            adapter.bootstrap_prepared_runtime(&handle, &request).await,
            Err(AdapterError::Rejected(
                "runtime returned mismatched prepared installation evidence".into(),
            )),
        );

        let original = adapter
            .bootstrap_prepared_runtime(&handle, &request)
            .await
            .unwrap();
        assert_eq!(original.receipt.rt_op_id, request.request.rt_op_id);
        assert_eq!(original.receipt.install_commands.len(), 1);

        request.authority_fence = 2;
        let replay = adapter
            .bootstrap_prepared_runtime(&handle, &request)
            .await
            .unwrap();
        assert_eq!(replay.authority_fence, 2);
        assert_eq!(replay.receipt, original.receipt);
        request.authority_fence = 1;
        assert_eq!(
            adapter.bootstrap_prepared_runtime(&handle, &request).await,
            Err(AdapterError::StaleFence { current_fence: 2 }),
        );

        let snapshot = backend.snapshot(&handle).await.unwrap();
        assert!(!snapshot.credential_delivered);
        assert!(snapshot.workspaces.is_empty());
    }
}
