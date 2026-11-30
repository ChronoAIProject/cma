use super::*;
use super::{
    execution::{SandboxOperationDispatcher, SandboxOperationEffects},
    fenced_timeout::{Confirmed, ExecError, OperationContext, Outcome},
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus as OperationStatus};

impl SandboxWorker {
    /// Execute a persisted claim after scoped acquisition and confirmed receiver custody.
    pub(crate) async fn execute_admitted<E: SandboxOperationEffects>(
        &self,
        store: &MongoSandboxStore,
        claimed: &OperationContext,
        effects: &E,
    ) -> Result<Outcome, ExecError> {
        if claimed.lease.owner_member != self.config.holder {
            return Ok(Outcome::Superseded);
        }
        let status = match claimed.lease.op_kind {
            MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox => {
                OperationStatus::Provisioning
            }
            MajorOpKind::PauseSandbox => OperationStatus::Pausing,
            MajorOpKind::ReviveSandbox => OperationStatus::Reviving,
            MajorOpKind::UpdateSandboxImage => OperationStatus::Rotating,
            MajorOpKind::RetireSandbox => OperationStatus::Retiring,
            _ => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Sandbox worker received a child operation",
                )
                .into())
            }
        };
        let phases = store.sandbox_phases(status.as_str());
        match phases.confirm_claim(claimed).await? {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
            Confirmed::StaleFence => return Ok(Outcome::StaleFence),
            Confirmed::Superseded => return Ok(Outcome::Superseded),
        }
        let mut current = claimed.clone();
        let server_now = phases.server_time_ms().await?;
        let started = tokio::time::Instant::now();
        if current.lease.lease_until_ms.saturating_sub(server_now) <= 3_000 {
            // A short pending R2 observation can yield before the periodic
            // heartbeat. Refresh a lease that would expire before the next sweep.
            match phases.renew_operation_lease(&current, server_now).await? {
                Confirmed::Applied(lease) | Confirmed::Replayed(lease) => current.lease = lease,
                Confirmed::StaleFence => return Ok(Outcome::StaleFence),
                Confirmed::Superseded => return Ok(Outcome::Superseded),
            }
        }
        let clock = || {
            let elapsed = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
            server_now.saturating_add(elapsed)
        };
        let attempt = crate::sandbox::lifecycle_failure::LifecycleAttempt::admitted(
            &claimed.keys(),
            claimed.attempt,
        );
        let executing = current.clone();
        let dispatcher = SandboxOperationDispatcher::new(&phases, &clock, effects);
        let mut run = Box::pin(dispatcher.run(&executing));
        let renew_after = Duration::from_secs(2);
        let result = loop {
            tokio::select! {
                completed = &mut run => break completed,
                () = tokio::time::sleep(renew_after) => {
                    let now_ms = phases.server_time_ms().await?;
                    match phases.renew_operation_lease(&current, now_ms).await? {
                        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => current.lease = lease,
                        Confirmed::StaleFence => break Ok(Outcome::StaleFence),
                        Confirmed::Superseded => break Ok(Outcome::Superseded),
                    }
                }
            }
        };
        tracing::debug!(
            attempt_id = %attempt.id(),
            operation = ?claimed.lease.op_kind,
            op_fence = claimed.lease.op_fence,
            owner_epoch = claimed.owner_epoch,
            deadline_at_ms = claimed.lease.deadline_at_ms,
            dispatch_server_time_ms = server_now,
            lease_until_ms = current.lease.lease_until_ms,
            outcome = ?result.as_ref().ok(),
            "Sandbox operation dispatch completed",
        );
        result
    }

    pub(super) async fn execute(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if sandbox.work.step == SandboxWorkStep::RunLifecycleOperation
            && sandbox
                .lifecycle
                .home_restore
                .as_ref()
                .is_some_and(|restore| {
                    restore.receipt.is_none()
                        || sandbox
                            .lifecycle
                            .operation
                            .as_ref()
                            .is_some_and(|operation| {
                                operation.authority().operation_id == restore.operation_id
                            })
                })
        {
            let waiting = support::WorkerFailure::new(
                "home_restore_wait_for_compatible_worker",
                "home restoration requires a compatible worker; pinned authority is retained",
                true,
            )
            .with_retry_kind(layer2_core::sandbox::work_retry::WorkRetryFailure::Waiting);
            return self.handle_lifecycle_failure(sandbox, waiting, now).await;
        }
        // Re-read before any retirement side effect, including channel teardown.
        // Admission requires old-worker exclusion; an existing hold never expires.
        if sandbox.status == layer2_core::sandbox::SandboxStatus::Retiring
            || sandbox.lifecycle.retirement_archive.is_some()
        {
            let current = self
                .dependencies
                .store
                .get_sandbox(&sandbox.id)
                .await?
                .ok_or(SandboxStoreError::NotFound)?;
            if current.retirement_archive_pending() || current.revision != sandbox.revision {
                return Err(SandboxStoreError::Conflict);
            }
        }
        if let Some(recovery) = sandbox.work.retirement_credential_recovery {
            if self.retirement_reauthorization_disabled(&sandbox) {
                let failure = support::WorkerFailure::new(
                    "owner_reauthorization_disabled",
                    "revision-fenced Operations resume is required",
                    false,
                );
                return self.retry_failure(sandbox, failure, now).await;
            }
            if recovery.admitted.is_none() {
                return self.probe_retirement_reauthorization(sandbox, now).await;
            }
        }
        // A replacement is funded only after its exact generation and home
        // are durably reserved. Cleanup must remain available without credit.
        if sandbox.runtime.is_some()
            && !matches!(
                sandbox.status,
                layer2_core::sandbox::SandboxStatus::Pausing
                    | layer2_core::sandbox::SandboxStatus::Retiring
                    | layer2_core::sandbox::SandboxStatus::Rotating
            )
        {
            if let Err(error) = self.funding.ensure_coverage(&sandbox, now).await {
                return self
                    .retry_failure(sandbox, super::support::funding_failure(error), now)
                    .await;
            }
        }
        if matches!(
            sandbox.work.step,
            SandboxWorkStep::StopAgents
                | SandboxWorkStep::RevokeRetirementCredentials
                | SandboxWorkStep::TeardownRuntime
                | SandboxWorkStep::MarkRetired
                | SandboxWorkStep::RetryRetiredRevocations
                | SandboxWorkStep::WaitForPurge
                | SandboxWorkStep::Purge
        ) {
            match self
                .dependencies
                .credentials
                .retire_channel(&sandbox, self.dependencies.agents.as_ref(), now)
                .await
            {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(error) => {
                    return self
                        .retry_failure(sandbox, support::credential_failure(error), now)
                        .await
                }
            }
        }
        if sandbox.lifecycle.checkpoint_capture.is_some() {
            return self
                .retry_failure(
                    sandbox,
                    support::WorkerFailure::retryable("checkpoint writer resumption is pending"),
                    now,
                )
                .await;
        }
        let requires_adoption = match sandbox.work.step {
            SandboxWorkStep::RunInstall
            | SandboxWorkStep::DeliverInitialCredential
            | SandboxWorkStep::DeliverRotatedCredential => true,
            SandboxWorkStep::CreateProfileWorkspace(_) => {
                self.dependencies.workspaces.requires_runtime_adoption()
            }
            _ => false,
        };
        if requires_adoption {
            let inspection_started = std::time::Instant::now();
            let initial_install = sandbox.work.step == SandboxWorkStep::RunInstall
                && sandbox.status == layer2_core::sandbox::SandboxStatus::Installing
                && sandbox.lifecycle.operation.is_none()
                && sandbox.runtime.as_ref().is_some_and(|binding| {
                    binding.provision_generation == Some(1) && binding.boot_id.is_some()
                })
                && sandbox.lifecycle.home.as_ref().is_some_and(|home| {
                    home.native_pool.is_some()
                        && home.receipt.is_some()
                        && home.request.policy.is_native_vct()
                })
                && sandbox.credential.key_generation == 0
                && !sandbox.credential.delivered
                && sandbox.credential.pending.is_none()
                && sandbox.credential.current.is_none();
            let consolidated_fallback =
                initial_install && self.config.native_install_fallback_enabled;
            let admission = if consolidated_fallback {
                layer3_adapter::InspectionAdmission::initial_install()
            } else {
                layer3_adapter::InspectionAdmission::ready()
            };
            let inspect = crate::sandbox::runtime_attachment::inspect_bound_runtime_after(
                self.dependencies.adapter.as_ref(),
                &sandbox,
                &self.config.deployment_id,
                &admission,
            );
            let attached = if initial_install {
                let fence = sandbox.work.lease.as_ref().map_or(0, |lease| lease.fence);
                let keys = layer2_core::operation_keys::DeterministicKeyTree::new(
                    sandbox.id.as_str(),
                    "initial-install",
                    fence,
                );
                let action = format!("diagnostic.initial_install.{}", sandbox.work.attempts);
                let trace = layer3_adapter::reopen_diagnostics::Trace::new(
                    crate::sandbox::lifecycle_failure::diagnostic_id(&keys, &action),
                    "initial_install",
                );
                tracing::info!(
                    sandbox_id = %sandbox.id,
                    attempt_id = %trace.attempt(),
                    consolidated_fallback,
                    "Initial native Install inspection started"
                );
                trace.run(inspect).await
            } else {
                inspect.await
            };
            tracing::info!(
                sandbox_id = %sandbox.id,
                step = ?sandbox.work.step,
                elapsed_ms = inspection_started.elapsed().as_millis() as u64,
                succeeded = attached.is_ok(),
                "Sandbox runtime inspection completed"
            );
            if let Err(error) = attached {
                return self
                    .handle_failure(sandbox, support::adapter_failure(error), now)
                    .await;
            }
        }
        self.execute_step(sandbox, now).await
    }

    // Keep the selected work future off the dispatch frame, as AgentWorker
    // does. Provisioning and teardown otherwise accumulate large nested poll
    // frames even when execute itself is boxed by its caller.
    fn execute_step(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<(), SandboxStoreError>> + Send + '_>> {
        match sandbox.work.step {
            SandboxWorkStep::ProvisionRuntime => Box::pin(self.provision(sandbox, now)),
            SandboxWorkStep::RunInstall => Box::pin(self.install(sandbox, now)),
            SandboxWorkStep::MintInitialCredential | SandboxWorkStep::MintRotatedCredential => {
                Box::pin(self.mint(sandbox, now))
            }
            SandboxWorkStep::DeliverInitialCredential
            | SandboxWorkStep::DeliverRotatedCredential => Box::pin(self.deliver(sandbox, now)),
            SandboxWorkStep::CreateProfileWorkspace(index) => {
                Box::pin(self.create_workspace(sandbox, index, now))
            }
            SandboxWorkStep::Activate => Box::pin(self.activate(sandbox, now)),
            SandboxWorkStep::WaitForCredentialRotation => {
                Box::pin(self.begin_rotation(sandbox, now))
            }
            SandboxWorkStep::RevokeRotatedCredential => Box::pin(self.revoke_rotated(sandbox, now)),
            SandboxWorkStep::FinishCredentialRotation => {
                Box::pin(self.finish_rotation(sandbox, now))
            }
            SandboxWorkStep::RunLifecycleOperation => Box::pin(self.run_lifecycle(sandbox, now)),
            SandboxWorkStep::StopAgents => Box::pin(self.stop_agents(sandbox, now)),
            SandboxWorkStep::RevokeRetirementCredentials => {
                Box::pin(self.revoke_for_retirement(sandbox, now))
            }
            SandboxWorkStep::TeardownRuntime => Box::pin(self.teardown(sandbox, now)),
            SandboxWorkStep::MarkRetired => Box::pin(self.mark_retired(sandbox, now)),
            SandboxWorkStep::RetryRetiredRevocations => {
                Box::pin(self.retry_retired_revoke(sandbox, now))
            }
            SandboxWorkStep::WaitForPurge => Box::pin(self.ready_to_purge(sandbox, now)),
            SandboxWorkStep::Purge => Box::pin(self.purge(sandbox, now)),
            SandboxWorkStep::None => Box::pin(self.fail_corrupt_claim(sandbox, now)),
        }
    }
}
