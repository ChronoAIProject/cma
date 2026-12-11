use super::*;

impl SandboxReconciler {
    pub(in crate::sandbox::reconciliation) async fn recover_missing(
        &self,
        sandbox: &Sandbox,
        observed_at: SystemTime,
        startup: bool,
        scope: Option<&layer2_core::agent_ownership::WorkScope<'_>>,
    ) -> Result<bool, SandboxStoreError> {
        let mut observation = loss_observation::LossObservation::new(&sandbox.id);
        // The caller captured this boundary before its final absence proof.
        // Never advance it after provider I/O: doing so would let an older
        // Pending/absent observation authorize recovery over newer Agent work.
        let interruption_cause =
            interruption::observe(self.adapter.as_ref(), sandbox, observed_at).await;
        self.check_current_sandbox(&sandbox.id)?;
        let request = SandboxRuntimeLossRequest {
            sandbox_id: sandbox.id.clone(),
            expected_revision: sandbox.revision,
            expected_lease: sandbox.operation_lease().cloned(),
            expected_runtime: sandbox.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: sandbox.lifecycle.home.is_some()
                && sandbox
                    .runtime
                    .as_ref()
                    .is_some_and(|binding| binding.runtime_id.starts_with("agent-sandbox:")),
            interruption_cause,
            observed_at: rfc3339_at(observed_at),
        };
        let outcome = measure(
            Stage::Transaction,
            async {
                if let Some((scope, publisher)) = scope
                    .zip(self.binding_publisher.as_ref())
                    .filter(|(_, publisher)| publisher.registered_membership)
                {
                    publisher
                        .store
                        .recover_registered_runtime_loss(request, scope)
                        .await
                } else if startup {
                    self.store.recover_startup_runtime_loss(request).await
                } else {
                    self.store.recover_runtime_loss(request).await
                }
            },
            diagnostics::loss_outcome,
        )
        .await;
        observation.finish(&outcome);
        let outcome = outcome?;
        Ok(matches!(
            outcome,
            SandboxRuntimeLossOutcome::RecoveryScheduled | SandboxRuntimeLossOutcome::Failed
        ))
    }
}
