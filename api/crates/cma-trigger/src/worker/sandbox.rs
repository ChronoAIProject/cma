use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::{CreateSandbox, SandboxOrigin, SandboxStatus};
use layer2_core::trigger_domain::Launch;

use crate::rules::{
    worker_assigned_resource, worker_new_resource, worker_resolve_sandbox,
    worker_sandbox_recovery_matches, worker_wait_sandbox_effect, ResolveSandboxAction,
    SandboxRecoveryOperation, WaitSandboxAction,
};

use super::driver::LaunchResourceEffect;
use super::effects::{worker_effect_kind, EffectOutcome};
use super::sandbox_progress::invalid_sandbox_result;
use super::support::{domain_error, resource_assignment, validate_sandbox_id};
use super::{FrozenLaunchContext, LaunchWorker, LaunchWorkerError};

impl LaunchWorker {
    pub(super) async fn resolve_sandbox(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let recorded = launch
            .work
            .effect
            .as_ref()
            .map(|effect| worker_effect_kind!(effect.kind));
        match worker_resolve_sandbox(recorded, resource_assignment!(&launch.resolution.sandbox)) {
            ResolveSandboxAction::Create => self.create_sandbox(launch, context, false, now).await,
            ResolveSandboxAction::Revive(id) => {
                let id = id.clone();
                self.revive_resolved_sandbox(launch, id, now).await
            }
            ResolveSandboxAction::ReadReused(id) => {
                let Some(sandbox) = self.read_sandbox(&launch, id, true, context, now).await?
                else {
                    return Ok(());
                };
                if sandbox.status == SandboxStatus::Paused || sandbox.can_cancel_pause() {
                    let id = id.clone();
                    self.revive_resolved_sandbox(launch, id, now).await
                } else {
                    self.record_sandbox(launch, sandbox.id, true, now).await
                }
            }
            ResolveSandboxAction::Refuse => self.fail_invalid_sandbox(launch, now).await,
        }
    }

    // formal: core — Apply the exact recorded Sandbox effect or inspect the Sandbox when no effect is retained. | rules::worker_wait_sandbox_effect
    pub(super) async fn wait_for_sandbox(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let recorded = launch
            .work
            .effect
            .as_ref()
            .map(|effect| worker_effect_kind!(effect.kind));
        match worker_wait_sandbox_effect(recorded) {
            WaitSandboxAction::Inspect => self.wait_for_sandbox_state(launch, context, now).await,
            WaitSandboxAction::Replace => self.create_sandbox(launch, context, true, now).await,
            WaitSandboxAction::Recover(operation) => {
                self.apply_wait_sandbox_effect(launch, operation, now).await
            }
            WaitSandboxAction::Refuse => self.fail_invalid_sandbox(launch, now).await,
        }
    }

    // formal: core — Select an initial or replacement Sandbox using the exact original assignment. | rules::worker_new_resource
    pub(super) async fn create_sandbox(
        &self,
        launch: Launch,
        context: &FrozenLaunchContext,
        replacing: bool,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let Ok(previous) =
            worker_new_resource(resource_assignment!(&launch.resolution.sandbox), replacing)
        else {
            return self.fail_invalid_sandbox(launch, now).await;
        };
        let previous = previous.cloned();
        let (caller, authority) = self.caller(&launch);
        let request = CreateSandbox {
            profile: context.revision.content.target.sandbox_profile.clone(),
            name: None,
            confirmed_digest: launch.trust.sandbox_digest.clone(),
            origin: SandboxOrigin::Trigger {
                launch_id: launch.id.to_string(),
            },
        };
        let outcome = self
            .apply_effect(
                launch,
                LaunchResourceEffect::CreateSandbox {
                    caller,
                    authority,
                    request,
                },
                now,
            )
            .await?;
        let EffectOutcome::Applied { launch, result_id } = outcome else {
            return Ok(());
        };
        let mut launch = *launch;
        let sandbox_id = match validate_sandbox_id(&result_id) {
            Ok(id) => id,
            Err(failure) => return self.settle_resource_failure(launch, failure, now).await,
        };
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = if let Some(previous) = previous {
            launch.replace_worker_reused_sandbox(
                &self.config.holder,
                fence,
                &previous,
                sandbox_id,
                at.clone(),
            )
        } else {
            launch.record_worker_sandbox(&self.config.holder, fence, sandbox_id, false, at.clone())
        }
        .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    // formal: core — Revive the selected reused Sandbox and require its exact returned ID before recording. | rules::worker_sandbox_recovery_matches
    async fn revive_resolved_sandbox(
        &self,
        launch: Launch,
        id: layer2_core::SandboxId,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let (caller, _) = self.caller(&launch);
        let launch_id = launch.id.to_string();
        let outcome = self
            .apply_effect(
                launch,
                LaunchResourceEffect::ReviveSandbox {
                    caller,
                    sandbox_id: id.clone(),
                    launch_id,
                    reused: true,
                },
                now,
            )
            .await?;
        let EffectOutcome::Applied { launch, result_id } = outcome else {
            return Ok(());
        };
        let launch = *launch;
        if !worker_sandbox_recovery_matches(id.as_str(), &result_id) {
            return self
                .settle_resource_failure(launch, invalid_sandbox_result(), now)
                .await;
        }
        self.record_sandbox(launch, id, true, now).await
    }

    // formal: core — Pass the original assigned Sandbox to the provider and require its exact receipt before settlement. | rules::worker_sandbox_recovery_matches
    pub(super) async fn revive_waiting_sandbox(
        &self,
        launch: Launch,
        id: layer2_core::SandboxId,
        reused: bool,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let (caller, _) = self.caller(&launch);
        let launch_id = launch.id.to_string();
        let outcome = self
            .apply_effect(
                launch,
                LaunchResourceEffect::ReviveSandbox {
                    caller,
                    sandbox_id: id.clone(),
                    launch_id,
                    reused,
                },
                now,
            )
            .await?;
        self.after_wait_sandbox_effect(outcome, id, now).await
    }

    // formal: core — Resume the selected Sandbox operation for the exact retained assignment. | rules::worker_assigned_resource
    async fn apply_wait_sandbox_effect(
        &self,
        launch: Launch,
        operation: SandboxRecoveryOperation,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let (id, reused) = resolved_sandbox(&launch)?;
        let (caller, _) = self.caller(&launch);
        let launch_id = launch.id.to_string();
        let request = match operation {
            SandboxRecoveryOperation::Revive => LaunchResourceEffect::ReviveSandbox {
                caller,
                sandbox_id: id.clone(),
                launch_id,
                reused,
            },
            SandboxRecoveryOperation::RepairServiceGrant => {
                LaunchResourceEffect::RepairSandboxServiceGrant {
                    caller,
                    sandbox_id: id.clone(),
                    launch_id,
                }
            }
        };
        let outcome = self.apply_effect(launch, request, now).await?;
        self.after_wait_sandbox_effect(outcome, id, now).await
    }

    // formal: core — Require the exact Sandbox receipt before settling the original effect and fence. | rules::worker_sandbox_recovery_matches
    pub(super) async fn after_wait_sandbox_effect(
        &self,
        outcome: EffectOutcome,
        expected_id: layer2_core::SandboxId,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let EffectOutcome::Applied { launch, result_id } = outcome else {
            return Ok(());
        };
        let mut launch = *launch;
        if !worker_sandbox_recovery_matches(expected_id.as_str(), &result_id) {
            return self
                .settle_resource_failure(launch, invalid_sandbox_result(), now)
                .await;
        }
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .settle_worker_sandbox_effect(
                &self.config.holder,
                fence,
                &expected_id,
                rfc3339_at(now + self.config.poll_delay),
                at.clone(),
            )
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    async fn record_sandbox(
        &self,
        mut launch: Launch,
        sandbox_id: layer2_core::SandboxId,
        reused: bool,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .record_worker_sandbox(&self.config.holder, fence, sandbox_id, reused, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }
}

// formal: core — Preserve the original Sandbox target and its reuse flag or return the fixed missing-target refusal. | rules::worker_assigned_resource
fn resolved_sandbox(launch: &Launch) -> Result<(layer2_core::SandboxId, bool), LaunchWorkerError> {
    worker_assigned_resource(resource_assignment!(&launch.resolution.sandbox))
        .map(|(id, reused)| (id.clone(), reused))
        .ok_or_else(|| LaunchWorkerError::Corrupt("Sandbox effect has no resolved target".into()))
}
