use super::scheduling::receiver_authority::SandboxDispatchAuthority;
use super::{
    execution::{persisted_sandbox_status, SandboxOperationDispatcher, SandboxOperationEffects},
    fenced_timeout::{Confirmed, ExecError, OperationContext, Outcome},
    SandboxWorker,
};
use crate::sandbox::lifecycle_diagnostics::Operation;
use crate::store::MongoSandboxStore;
use cma_sandbox_ops::worker::{
    receiver_acquisition::advance_server_time_ms, receiver_acquisition_rules::worker_execution_owner,
};
use layer2_core::agent_ownership::OwnershipCoordinator;
use layer2_core::sandbox::store::SandboxStoreError;
use std::sync::Arc;
use std::time::Duration;

impl SandboxWorker {
    pub(crate) fn install_lifecycle_renewal(
        &self,
        ownership: Arc<OwnershipCoordinator>,
    ) -> Result<(), SandboxStoreError> {
        self.lifecycle_renewal.set(ownership).map_err(|_| {
            SandboxStoreError::InvalidTransaction("Sandbox lease renewal is already registered")
        })
    }

    #[cfg(test)]
    pub(crate) async fn execute_admitted<E: SandboxOperationEffects>(
        &self,
        store: &MongoSandboxStore,
        claimed: &OperationContext,
        effects: &E,
    ) -> Result<Outcome, ExecError> {
        self.execute_admitted_with_authority(store, claimed, None, effects)
            .await
    }

    /// Execute a persisted claim after scoped acquisition and confirmed custody.
    // formal: blocked — Use the exact numbered holder before opening the Store phase and advance only the selected server-clock sample. | Mongo claim, clock and dispatcher futures | worker_execution_owner, advance_receiver_server_time | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::sandbox_takeover_continues_the_budget_and_fences_the_old_holder
    pub(super) async fn execute_admitted_with_authority<E: SandboxOperationEffects>(
        &self,
        store: &MongoSandboxStore,
        claimed: &OperationContext,
        authority: Option<&SandboxDispatchAuthority>,
        effects: &E,
    ) -> Result<Outcome, ExecError> {
        if !worker_execution_owner(&claimed.lease, &self.config.holder) {
            return Ok(Outcome::Superseded);
        }
        let status = persisted_sandbox_status(claimed.lease.op_kind)?;
        let phases = store.sandbox_phases(status.as_str());
        // Scoped acquisition already confirmed the exact claim immediately
        // before handing off `authority`; unguarded test callers still check it.
        if authority.is_none() {
            match phases.confirm_claim(claimed).await? {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
                Confirmed::StaleFence => return Ok(Outcome::StaleFence),
                Confirmed::Superseded => return Ok(Outcome::Superseded),
            }
        }
        let (server_now, started) = match authority.and_then(SandboxDispatchAuthority::server_clock)
        {
            Some(clock) => clock,
            None => {
                let started = tokio::time::Instant::now();
                (phases.server_time_ms().await?, started)
            }
        };
        let clock = || advance_server_time_ms(server_now, started);
        let diagnostics = Operation::numbered(
            &claimed.sandbox_id,
            &claimed.lease,
            status.as_str(),
            claimed.attempt,
        );
        diagnostics.claimed();
        let attempt = crate::sandbox::lifecycle_failure::LifecycleAttempt::admitted(
            &claimed.keys(),
            claimed.attempt,
        );
        let dispatcher = SandboxOperationDispatcher::new(&phases, &clock, effects)
            .with_receiver_authority(authority);
        let result = if let Some(ownership) = self.lifecycle_renewal.get() {
            let renewing = dispatcher.with_renewal(ownership, store);
            pinned_dispatch(&renewing, claimed).await
        } else {
            if self.config.renewable_work && !cfg!(test) {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Sandbox lease renewal is unregistered",
                )
                .into());
            }
            let mut current = claimed.clone();
            let mut run = Box::pin(dispatcher.run(claimed));
            loop {
                tokio::select! {
                    completed = &mut run => break completed,
                    () = tokio::time::sleep(Duration::from_secs(2)) => {
                        let now_ms = phases.server_time_ms().await?;
                        match phases.renew_operation_lease(&current, now_ms).await? {
                            Confirmed::Applied(lease) | Confirmed::Replayed(lease) => current.lease = lease,
                            Confirmed::StaleFence => break Ok(Outcome::StaleFence),
                            Confirmed::Superseded => break Ok(Outcome::Superseded),
                        }
                    }
                }
            }
        };
        diagnostics.dispatch_finished(&result);
        tracing::debug!(
            attempt_id = %attempt.id(),
            operation = ?claimed.lease.op_kind,
            op_fence = claimed.lease.op_fence,
            owner_epoch = claimed.owner_epoch,
            deadline_at_ms = claimed.lease.deadline_at_ms,
            dispatch_server_time_ms = server_now,
            admitted_lease_until_ms = claimed.lease.lease_until_ms,
            outcome = ?result.as_ref().ok(),
            "Sandbox operation dispatch completed",
        );
        result
    }
}

/// Build the renewable numbered dispatch in this synchronous frame and pin it
/// on the heap, so the awaiting execution frame keeps only a pointer while
/// the dispatcher, timeout guard and effect run. Boxing inside the async
/// caller would still reserve the construction temporary on its stack.
fn pinned_dispatch<'a, E: SandboxOperationEffects>(
    dispatcher: &'a SandboxOperationDispatcher<'a, E>,
    claimed: &'a OperationContext,
) -> impl std::future::Future<Output = Result<Outcome, ExecError>> + 'a {
    Box::pin(dispatcher.run(claimed))
}
