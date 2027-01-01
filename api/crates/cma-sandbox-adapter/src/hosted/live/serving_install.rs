use super::HostedAdapter;
use crate::hosted::live::control_correlation::prepared_install_evidence_matches;
use crate::wire::v4::*;
use crate::{Result, RuntimeHandle};
use crate::hosted_install;

impl HostedAdapter {
    #[cfg(test)]
    pub(in crate::hosted::live) async fn bind_bootstrap_fixture(
        &self,
        handle: &RuntimeHandle,
        spec: &crate::SandboxSpec,
        generation: u64,
    ) -> crate::Result<String> {
        let request = self.deployment.render_runtime(spec, generation)?;
        let digest = crate::provider_request_digest(&request)?;
        let identity = crate::hosted::live::provider_request_identity(&request)?;
        self.attach_state(handle.clone(), spec, identity).await?;
        Ok(digest)
    }

    // formal: blocked — Pass the actual prepared bootstrap and receiver validation to the checked installation driver. | Async provider bootstrap and retained receiver | Preserve the exact original provider request, install evidence and effect order. | hosted::live::adapter::install::tests::hosted_prepared_bootstrap_replays_without_credentials_or_workspace
    pub(super) async fn bootstrap_prepared_exact(
        &self,
        handle: &RuntimeHandle,
        request: &BootstrapPreparedRuntimeRequest,
    ) -> Result<BootstrapPreparedRuntimeResponse> {
        hosted_install::bootstrap_prepared(
            request,
            async {
                self.verify_mutation_target(handle, request)
                    .await
                    .map(|_| ())
            },
            async || {
                self.backend
                    .bootstrap_prepared_runtime(handle, request)
                    .await
            },
            prepared_install_evidence_matches,
        )
        .await
    }
    // formal: blocked — Pass the actual bootstrap and retained Home to the checked installation driver. | Async provider bootstrap and retained receiver | Validate the original mutation target before invoking the provider and correlate its original receipt. | hosted::live::receipt_tests::hosted_adapter_rejects_semantically_corrupt_runtime_receipts
    pub(super) async fn bootstrap_exact(
        &self,
        handle: &RuntimeHandle,
        request: &BootstrapRuntimeRequest,
    ) -> Result<BootstrapRuntimeResponse> {
        hosted_install::bootstrap(
            request,
            async {
                self.verify_mutation_target(handle, request)
                    .await
                    .map(|state| state.home_directory)
            },
            async || self.backend.bootstrap_runtime(handle, request).await,
            crate::workspace_prepare_observation::invalid_receipt,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use crate::hosted::live::memory::lifecycle_tests::{envelope, fixture};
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
