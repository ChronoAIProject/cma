//! Follow only immediately due progress; retries and external waits yield the sweep.
use super::SandboxWorker;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxLifecycleOperation, SandboxStatus, SandboxWorkStep};
use layer2_core::{rfc3339_at, SandboxId};
use std::time::SystemTime;

pub(super) fn can_follow(sandbox: &Sandbox) -> bool {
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
pub(super) fn phase(sandbox: &Sandbox) -> Option<String> {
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
