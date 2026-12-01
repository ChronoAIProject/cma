//! Test driver for ordinary-work fixtures pending their operation-specific ports.

use super::*;
use layer2_core::sandbox::store::{ClaimedWork, WorkAuthority, WORK_LEASE_SECONDS};
use layer2_core::sandbox::SandboxStatus;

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
            SandboxWorkStep::DeliverInitialCredential => true,
            SandboxWorkStep::CreateProfileWorkspace(_) => {
                self.dependencies.workspaces.requires_runtime_adoption()
            }
            _ => false,
        };
        if requires_adoption {
            let inspection_started = std::time::Instant::now();
            let attached = crate::sandbox::runtime_attachment::inspect_bound_runtime_after(
                self.dependencies.adapter.as_ref(),
                &sandbox,
                &self.config.deployment_id,
                &layer3_adapter::InspectionAdmission::ready(),
            )
            .await;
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
                SandboxWorkStep::MintInitialCredential => Box::pin(self.mint(sandbox, now)),
                SandboxWorkStep::DeliverInitialCredential => Box::pin(self.deliver(sandbox, now)),
                SandboxWorkStep::CreateProfileWorkspace(index) => {
                    Box::pin(self.create_workspace(sandbox, index, now))
                }
                SandboxWorkStep::Activate => Box::pin(self.activate(sandbox, now)),
                _ => {
                    return Err(SandboxStoreError::InvalidTransaction(
                        "fixture work requires an admitted operation",
                    ));
                }
            };
        effect.await
    }
}

fn can_follow(sandbox: &Sandbox) -> bool {
    matches!(
        sandbox.status,
        SandboxStatus::Provisioning | SandboxStatus::Installing
    ) && sandbox.runtime.is_some()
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
            claim_ms,
            execution_ms = started.elapsed().as_millis() as u64,
            published = result.is_ok(),
            "Sandbox work attempt completed"
        );
        result?;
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
