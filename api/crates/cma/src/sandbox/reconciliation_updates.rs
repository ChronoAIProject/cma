//! Daily managed-runtime updates: observation is durable and admission is idle-fenced.
use super::SandboxReconciler;
use layer2_core::sandbox::store::{SandboxImageRotationRequest, SandboxStoreError};
use layer2_core::{rfc3339_at, SandboxId};
use std::time::SystemTime;

impl SandboxReconciler {
    pub(super) async fn reconcile_runtime_update(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let Some(release) = self.released.as_ref().map(|released| released.snapshot()) else {
            return Ok(false);
        };
        let stamp = rfc3339_at(now);
        for _ in 0..4 {
            let policy = match self.policy.automatic_runtime_update_policy().await {
                Ok(policy) => policy.filter(|policy| policy.enabled_at(&stamp)),
                Err(_) => {
                    tracing::warn!("automatic runtime update policy is unavailable");
                    None
                }
            };
            let Some(mut sandbox) = self.store.get_sandbox(id).await? else {
                return Ok(false);
            };
            match self.store.qualify_retained_machine(&sandbox, &stamp).await {
                Ok(Some(qualified)) => sandbox = qualified,
                Ok(None) => {}
                Err(SandboxStoreError::Conflict) => continue,
                Err(error) => return Err(error),
            }
            let revision = sandbox.revision;
            if policy.is_none()
                && sandbox
                    .runtime_update_request()
                    .is_none_or(|request| request.automatic || request.completed_at.is_some())
            {
                return Ok(false);
            }
            if let Some(policy) = &policy {
                if let Some((lane, target)) =
                    self.store.managed_runtime_for_release(&sandbox, &release)
                {
                    if sandbox
                        .check_daily_runtime_update_since(target, &stamp, policy)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                    {
                        match self
                            .store
                            .save_automatic_runtime_update(
                                revision,
                                sandbox.clone(),
                                &release,
                                lane,
                                policy,
                            )
                            .await
                        {
                            Ok(()) => {}
                            Err(SandboxStoreError::Conflict) => continue,
                            Err(error) => return Err(error),
                        }
                    }
                }
            }
            let Some(request) = sandbox.runtime_update_request().filter(|request| {
                request.completed_at.is_none()
                    && (!request.automatic
                        || policy
                            .as_ref()
                            .is_some_and(|policy| policy.covers(request, &stamp)))
            }) else {
                return Ok(false);
            };
            if request.started_at.is_none() && request.failure.is_none() {
                // The store transaction rereads every Agent and fences message
                // admission before moving the Sandbox into rotation.
                self.store
                    .schedule_image_rotation(SandboxImageRotationRequest {
                        sandbox_id: id.clone(),
                        requested_at: stamp,
                        expected_runtime_version: request.target_version.clone(),
                    })
                    .await?;
            }
            return Ok(true);
        }
        // Contention means user activity won. Try again on the next maintenance pass.
        Ok(true)
    }
}
