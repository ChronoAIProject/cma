use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransactionError, WorkAuthority};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxEventKind, SandboxStatus, SandboxWorkStep,
};

use super::{support::WorkerFailure, SandboxWorker};

const INSTALLING_ATTEMPTS: usize = 3;

impl SandboxWorker {
    /// Retry the transaction using the verified provider result. A fresh work
    /// claim is required before redispatching the exact provider allocation.
    pub(super) async fn publish_runtime_binding(
        &self,
        observed: Sandbox,
        binding: RuntimeBinding,
        step: SandboxWorkStep,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let mut current = observed.clone();
        for _ in 0..INSTALLING_ATTEMPTS {
            WorkAuthority::current()?;
            let mut next = current;
            if next.runtime.is_some() {
                next.work.prepared_installation_digest = None;
            } else {
                next.lifecycle.runtime_generation_high_water =
                    next.lifecycle.runtime_generation_high_water.max(1);
            }
            next.runtime = Some(binding.clone());
            let at = now + started.elapsed();
            match self
                .advance_at(
                    next,
                    step,
                    at,
                    at,
                    SandboxEventKind::WorkStepCompleted {
                        step: SandboxWorkStep::ProvisionRuntime,
                    },
                )
                .await
            {
                Ok(()) => return Ok(()),
                Err(
                    SandboxTransactionError::Aborted(_)
                    | SandboxTransactionError::Store(SandboxStoreError::Conflict),
                ) => {}
                Err(error) => return Err(error.into()),
            }

            current = self
                .dependencies
                .store
                .get_sandbox(&observed.id)
                .await?
                .filter(|current| same_provisioning(&observed, current, now + started.elapsed()))
                .ok_or(SandboxStoreError::Conflict)?;
        }

        WorkAuthority::current()?;
        self.retry_failure(
            current,
            WorkerFailure::retryable("Runtime binding publication did not commit"),
            now + started.elapsed(),
        )
        .await
    }
}

fn same_provisioning(observed: &Sandbox, current: &Sandbox, at: SystemTime) -> bool {
    current.status == SandboxStatus::Provisioning
        && current.work.step == SandboxWorkStep::ProvisionRuntime
        && matches!((&observed.work.lease, &current.work.lease),
            (Some(old), Some(new)) if new.holder == old.holder
                && new.fence == old.fence && new.expires_at > rfc3339_at(at))
        && current.owner == observed.owner
        && current.origin == observed.origin
        && current.runtime == observed.runtime
        && current.profile == observed.profile
        && current.credential == observed.credential
        && current.work.execution == observed.work.execution
        && current.work.prepared_installation_digest == observed.work.prepared_installation_digest
        && current.lifecycle.home == observed.lifecycle.home
        && current.lifecycle.runtime_generation_high_water
            == observed.lifecycle.runtime_generation_high_water
        && current.lifecycle.runtime_provision == observed.lifecycle.runtime_provision
        && current.lifecycle.home_restore == observed.lifecycle.home_restore
        && current.lifecycle.home_recovery == observed.lifecycle.home_recovery
        && current.lifecycle.runtime_image_origin == observed.lifecycle.runtime_image_origin
        && current.lifecycle.custom_runtime == observed.lifecycle.custom_runtime
        && current.lifecycle.retained_startup_policy == observed.lifecycle.retained_startup_policy
        && current.lifecycle.runtime_migration_admission
            == observed.lifecycle.runtime_migration_admission
        && current.lifecycle.suspended_runtime == observed.lifecycle.suspended_runtime
        && current
            .operation_lease()
            .map(|lease| (lease.op_id.as_str(), lease.op_fence, lease.phase))
            == observed
                .operation_lease()
                .map(|lease| (lease.op_id.as_str(), lease.op_fence, lease.phase))
        && current.lifecycle.checkpoint_capture.is_none()
        && !current.retirement_archive_pending()
}
