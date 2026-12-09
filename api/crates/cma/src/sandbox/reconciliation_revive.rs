use super::*;

impl SandboxReconciler {
    pub(crate) fn with_revive_recovery_worker(
        mut self,
        worker: Arc<crate::sandbox::worker::SandboxWorker>,
    ) -> Self {
        self.revive_recovery_worker = Some(worker);
        self
    }

    pub(in crate::sandbox) async fn reconcile_dispatched_revive(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        sandbox: &Sandbox,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let (Some(worker), Some(routing), Some(publisher), Some(lease)) = (
            self.revive_recovery_worker.as_ref(),
            self.routing.as_ref(),
            self.binding_publisher.as_ref(),
            sandbox.in_flight_operation(),
        ) else {
            return Ok(true);
        };
        if !publisher
            .store
            .dispatched_revive_rollback_due(sandbox, lease)
            .await?
        {
            return Ok(true);
        }
        if !current() {
            return Ok(false);
        }
        // Settle through the ordinary fenced worker. Its deadline and provider
        // quiescence checks still control the terminal write.
        worker
            .run_scoped_operation(&sandbox.id, routing, SystemTime::now(), Some(&lease.op_id))
            .await?;
        if !current() {
            return Ok(false);
        }
        let ReconciliationSandbox::Present(settled) =
            self.store.reconciliation_sandbox(&sandbox.id).await?
        else {
            return Ok(true);
        };
        if settled.status == SandboxStatus::Paused {
            self.store.recover_lost_revive(&settled, scope).await?;
        }
        Ok(current())
    }
}
