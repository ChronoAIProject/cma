//! Native retained-home effects for Pause and same-image Revive.

use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{AdapterError, Result, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus};

use crate::sandbox::runtime_attachment::retained_runtime_request;

use super::SandboxWorker;

impl SandboxWorker {
    /// The adapter waits for exact controller suspension and complete compute
    /// absence before it reports success.
    pub(super) async fn suspend_retained_sandbox(&self, sandbox: &Sandbox) -> Result<()> {
        let binding = sandbox.runtime.as_ref().ok_or_else(|| {
            AdapterError::Rejected("Pause has no recorded runtime binding".into())
        })?;
        let request = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        self.dependencies.adapter.suspend_runtime(&request).await
    }

    /// The dispatcher supplies the image and generation from the fenced
    /// admission document. Return the observed boot for the reopen batch.
    #[allow(dead_code, reason = "B1 wires the scoped Op 7 effects at cutover")]
    pub(crate) async fn resume_retained_sandbox(
        &self,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> Result<(RuntimeHandle, RuntimeStatus)> {
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .filter(|binding| binding.runtime_version == admitted_image)
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained image changed".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
        home.validate_for(sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if sandbox.status != SandboxStatus::Reviving
            || sandbox.runtime.is_some()
            || admitted_image.is_empty()
            || generation != sandbox.lifecycle.runtime_generation_high_water
            || generation <= home.source_generation
        {
            return Err(AdapterError::Rejected("Op 7 admission changed".into()));
        }

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        if previous.spec.runtime_image.as_deref() != Some(admitted_image) {
            return Err(AdapterError::Rejected("Op 7 adoption image changed".into()));
        }
        let mut successor = RuntimeProvisionRequest::new(generation, previous.spec.clone());
        successor.spec.reaches = sandbox
            .credential
            .effective_reaches()
            .iter()
            .map(ToString::to_string)
            .collect();
        successor.funded_until = funded_until;
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(admitted_image)
        );
        let adapter = &self.dependencies.adapter;
        let handle = adapter.resume_runtime(&previous, &successor).await?;
        if handle != previous.handle {
            return Err(AdapterError::Rejected(
                "Op 7 changed the retained runtime handle".into(),
            ));
        }
        let status = adapter.runtime_status(&handle).await?;
        status.validate_for(&layer3_adapter::RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: home.home_identity.clone(),
        })?;
        if !status.installation_ready
            || status.restore_pending
            || binding.boot_id.as_ref() == Some(&status.boot_id)
        {
            return Err(AdapterError::Rejected(
                "Op 7 successor boot did not confirm the retained home".into(),
            ));
        }
        Ok((handle, status))
    }
}
