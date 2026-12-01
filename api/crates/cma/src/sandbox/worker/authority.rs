//! Test driver for ordinary-work fixtures pending their operation-specific ports.

use super::*;
use layer2_core::sandbox::store::{ClaimedWork, WorkAuthority, WORK_LEASE_SECONDS};
use layer2_core::sandbox::{SandboxLifecycleOperation, SandboxStatus};

impl SandboxWorker {
    pub(super) async fn run_renewable(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
        claiming: tokio::time::Instant,
    ) -> Result<bool, SandboxStoreError> {
        let authority =
            WorkAuthority::new(ClaimedWork::Sandbox(Box::new(sandbox.clone())), claiming);
        let claim_ms = claiming.elapsed().as_millis() as u64;
        // Keep the authority scope's stack frame bounded: worker execution is
        // a large state machine and must not be embedded in the renewal loop.
        let work = Box::pin(layer2_core::agent_ownership::transport_observation_scope(
            self.run_claimed(sandbox.clone(), now, claim_ms),
        ));
        let result = self
            .dependencies
            .store
            .scope_sandbox_publication(Box::pin(async {
                authority
                    .run(work, || {
                        Box::pin(async {
                            let at = now + claiming.elapsed();
                            let grant = self
                                .dependencies
                                .store
                                .renew_sandbox_authority(
                                    &sandbox,
                                    &rfc3339_at(at),
                                    &rfc3339_at(at + Duration::from_secs(WORK_LEASE_SECONDS)),
                                )
                                .await?;
                            if let Some(grant) = &grant {
                                tracing::debug!(sandbox_id = %sandbox.id,
                                    valid_for_ms = grant.valid_for.as_millis() as u64,
                                    "Sandbox work authority renewed");
                            }
                            Ok(grant)
                        })
                    })
                    .await
            }))
            .await;
        if result.is_err() {
            tracing::warn!(sandbox_id = %sandbox.id, step = ?sandbox.work.step,
                "Sandbox work ended without renewed publication authority");
        }
        result
    }
}

impl SandboxWorker {
    pub(super) async fn execute_fixture_work(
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
        let effect: Pin<Box<dyn Future<Output = Result<(), SandboxStoreError>> + Send + '_>> =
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
                SandboxWorkStep::RevokeRotatedCredential => {
                    Box::pin(self.revoke_rotated(sandbox, now))
                }
                SandboxWorkStep::FinishCredentialRotation => {
                    Box::pin(self.finish_rotation(sandbox, now))
                }
                SandboxWorkStep::RunLifecycleOperation => {
                    Box::pin(self.run_lifecycle(sandbox, now))
                }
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
            };
        effect.await
    }
}

fn can_follow(sandbox: &Sandbox) -> bool {
    (sandbox.status == SandboxStatus::CredentialRotating
        && matches!(
            sandbox.work.step,
            SandboxWorkStep::MintRotatedCredential
                | SandboxWorkStep::DeliverRotatedCredential
                | SandboxWorkStep::RevokeRotatedCredential
                | SandboxWorkStep::FinishCredentialRotation
        ))
        || (matches!(
            sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Installing
        ) && sandbox.runtime.is_some())
        || (sandbox.work.step == SandboxWorkStep::RunLifecycleOperation
            && sandbox.lifecycle.operation.is_some())
        || (sandbox.status == SandboxStatus::Retiring
            && matches!(
                sandbox.work.step,
                SandboxWorkStep::StopAgents
                    | SandboxWorkStep::RevokeRetirementCredentials
                    | SandboxWorkStep::TeardownRuntime
                    | SandboxWorkStep::MarkRetired
            ))
}

/// Only enum phase names enter telemetry, never operation authority or credentials.
fn phase(sandbox: &Sandbox) -> Option<String> {
    sandbox
        .lifecycle
        .operation
        .as_ref()
        .map(|operation| match operation {
            SandboxLifecycleOperation::Pause { phase, .. } => format!("pause.{phase:?}"),
            SandboxLifecycleOperation::Revive { phase, .. } => format!("revive.{phase:?}"),
            SandboxLifecycleOperation::ImageRotation { phase, .. } => format!("rotation.{phase:?}"),
        })
}

impl SandboxWorker {
    pub(super) async fn run_scheduled(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let progressed = self.run_one(id, now).await?;
        if !progressed {
            return Ok(false);
        }
        // Follow committed local progress without waiting for another sweep.
        // Every effect still requires a fresh store-issued lease and fence.
        for _ in 0..16 {
            let Some(sandbox) = self.dependencies.store.get_sandbox(id).await? else {
                break;
            };
            if !can_follow(&sandbox)
                || sandbox.work.attempts != 0
                || !sandbox.work.is_due(&rfc3339_at(now + started.elapsed()))
            {
                break;
            }
            if !self.run_one(id, now + started.elapsed()).await? {
                break;
            }
        }
        Ok(true)
    }
}

impl SandboxWorker {
    pub(super) async fn run_claimed(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
        claim_ms: u64,
    ) -> Result<bool, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let result = Box::pin(self.execute_fixture_work(sandbox.clone(), now)).await;
        tracing::info!(
            sandbox_id = %sandbox.id,
            step = ?sandbox.work.step,
            lifecycle_phase = ?phase(&sandbox),
            claim_ms,
            execution_ms = started.elapsed().as_millis() as u64,
            published = result.is_ok(),
            "Sandbox work attempt completed"
        );
        if let Err(error) = result {
            if error != SandboxStoreError::Conflict
                || !self
                    .retry_conflicted_lifecycle(&sandbox, now + started.elapsed())
                    .await?
            {
                return Err(error);
            }
        }
        Ok(true)
    }

    pub(in crate::sandbox) async fn run_renewable_claim_for_test(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        self.run_renewable(sandbox, now, tokio::time::Instant::now())
            .await
    }

    pub(in crate::sandbox) async fn resume_claim_for_test(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        layer2_core::agent_ownership::transport_observation_scope(self.run_claimed(sandbox, now, 0))
            .await
    }

    /// A finished attempt must not leave its long capture lease blocking a retry
    /// after unrelated metadata cleanup wins the revision CAS. Re-read current
    /// state, preserve its changes, and release only our unchanged operation.
    async fn retry_conflicted_lifecycle(
        &self,
        claimed: &Sandbox,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        if claimed.work.step != SandboxWorkStep::RunLifecycleOperation {
            return Ok(false);
        }
        let started = tokio::time::Instant::now();
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(50 << (attempt - 1))).await;
            }
            let Some(current) = self.dependencies.store.get_sandbox(&claimed.id).await? else {
                return Ok(false);
            };
            if !matches!((&current.work.lease, &claimed.work.lease),
                (Some(current), Some(original)) if current.holder == original.holder
                    && current.fence == original.fence && current.expires_at >= original.expires_at)
                || current.work.step != claimed.work.step
                || current.lifecycle.operation != claimed.lifecycle.operation
                || current.runtime != claimed.runtime
                || current.credential != claimed.credential
                || current.status != claimed.status
            {
                return Ok(false);
            }
            match self
                .handle_lifecycle_failure(
                    current,
                    support::WorkerFailure::retryable(
                        "lifecycle publication conflicted with concurrent metadata changes",
                    ),
                    now + started.elapsed(),
                )
                .await
            {
                Ok(()) => return Ok(true),
                // Retry publication can contend too. Re-read all guards before
                // releasing the same lease; an unknown commit never loops here.
                Err(SandboxStoreError::Conflict) => {}
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    pub(in crate::sandbox) async fn run_claimed_for_test(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        self.run_claimed(sandbox, now, 0).await
    }

    pub(in crate::sandbox) async fn execute_claimed_for_test(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        Box::pin(self.execute_fixture_work(sandbox, now)).await
    }
}
