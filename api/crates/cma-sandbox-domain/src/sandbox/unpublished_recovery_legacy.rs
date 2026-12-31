use super::{Sandbox, SandboxStatus};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Preselection only. A trusted verifier must prove the exact current allocation,
    /// same home, and process absence; admission must fence the complete empty child set.
    pub fn legacy_unpublished_allocation(&self) -> bool {
        self.status == SandboxStatus::Failed
            && self.runtime.is_none()
            && self.in_flight_operation().is_none()
            && self.work.lease.is_none()
            && self
                .failure
                .as_ref()
                .is_some_and(|f| f.class == "provisioning_failed")
            && self.lifecycle.failed_provision.is_none()
            && self.lifecycle.runtime_provision.is_none()
            && self.lifecycle.home_recovery.is_none()
            && self.lifecycle.checkpoint_capture.is_none()
            && self.lifecycle.unpublished_recovery.is_none()
            && !self.lifecycle.unpublished_recovery_attempted
            && self
                .lifecycle
                .suspended_runtime
                .as_ref()
                .is_some_and(|source| {
                    source.provision_generation.is_some_and(|generation| {
                        generation > 0 && generation < self.lifecycle.runtime_generation_high_water
                    })
                })
            && self.supports_retained_runtime_update()
    }

    pub fn unpublished_allocation_source(&self) -> bool {
        self.stalled_unpublished_revival()
            || self.failed_unpublished_provision()
            || self.legacy_unpublished_allocation()
    }
}
