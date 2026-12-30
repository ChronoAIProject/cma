use super::{RuntimeBinding, Sandbox, SandboxStatus};
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Exact persisted source; a stalled revival keeps its source suspended even
    /// when the provider has not completed the previous generation reservation.
    pub fn unpublished_recovery_binding(&self) -> Option<&RuntimeBinding> {
        self.runtime.as_ref().or_else(|| {
            if self.unpublished_allocation_source() {
                self.lifecycle.suspended_runtime.as_deref()
            } else {
                None
            }
        })
    }

    pub fn stalled_unpublished_revival(&self) -> bool {
        let Some(lease) = self.in_flight_operation() else {
            return false;
        };
        self.status == SandboxStatus::Reviving
            && lease.op_kind == MajorOpKind::ReviveSandbox
            && lease.phase == OpExecPhase::Executing
            && self.runtime.is_none()
            && self.work.attempts > 0
            && self
                .lifecycle
                .runtime_provision
                .as_ref()
                .is_some_and(|reservation| {
                    reservation.operation_id == lease.op_id
                        && reservation.generation == self.lifecycle.runtime_generation_high_water
                        && self
                            .lifecycle
                            .suspended_runtime
                            .as_ref()
                            .is_some_and(|binding| {
                                binding.provision_generation.is_some_and(|source| {
                                    source > 0
                                        && source < reservation.generation
                                        && self.retained_home_recovery().is_some_and(|home| {
                                            home.source_generation == source
                                                && home.validate_for(self).is_ok()
                                        })
                                })
                            })
                })
            && self.lifecycle.unpublished_recovery.is_none()
            && !self.lifecycle.unpublished_recovery_attempted
    }

    fn stalled_unpublished_reopen(&self) -> bool {
        let Some(lease) = self.in_flight_operation() else {
            return false;
        };
        let parked_update = lease.op_kind == MajorOpKind::UpdateSandboxImage
            && lease.phase == OpExecPhase::FencingRollback
            && self.runtime_update_request().is_some_and(|request| {
                request.started_at.is_some() && !request.is_terminal() && request.failure.is_some()
            });
        let executing_retry = lease.phase == OpExecPhase::Executing && self.work.attempts > 0;
        (parked_update || executing_retry)
            && matches!(
                lease.op_kind,
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
            )
            && self.lifecycle.runtime_provision.is_none()
            && self.lifecycle.suspended_runtime.is_none()
            && self.runtime.as_ref().is_some_and(|binding| {
                binding.provision_generation == Some(self.lifecycle.runtime_generation_high_water)
                    && binding.boot_id.is_some()
                    && binding.valid_boot_id()
                    && self.retained_home_recovery().is_some_and(|home| {
                        home.source_generation < self.lifecycle.runtime_generation_high_water
                            && home.validate_for(self).is_ok()
                    })
            })
    }

    /// Discovery and transactional admission share the same pinned target.
    pub fn automatic_unpublished_recovery_target(&self) -> Option<&str> {
        if self.lifecycle.unpublished_recovery_attempted
            || self.lifecycle.unpublished_recovery.is_some()
        {
            return None;
        }
        let source = self
            .unpublished_recovery_binding()?
            .runtime_version
            .as_str();
        if !super::runtime_update::valid_version(source)
            || self
                .open_runtime_update_request()
                .is_some_and(|request| request.target_version != source)
        {
            return None;
        }
        Some(source)
    }

    /// Cheap preselection only; complete child and native proof is still required.
    pub fn unpublished_recovery_candidate(&self) -> bool {
        if !(self.supports_retained_runtime_update()
            || self.supports_retained_custom_runtime_recovery())
            || self.unpublished_recovery_binding().is_none()
            || self.work.lease.is_some()
            || (self.in_flight_operation().is_some()
                && !self.stalled_unpublished_revival()
                && !self.stalled_unpublished_reopen())
            || self.lifecycle.checkpoint_capture.is_some()
            || (self.lifecycle.runtime_provision.is_some() && !self.stalled_unpublished_revival())
            || self
                .lifecycle
                .unpublished_recovery
                .as_ref()
                .is_some_and(|recovery| {
                    recovery.quiescence.is_none()
                        || self
                            .runtime
                            .as_ref()
                            .and_then(|binding| binding.provision_generation)
                            .is_none_or(|generation| {
                                generation <= recovery.proof.runtime_generation
                            })
                })
            || self.credential.current.is_none()
        {
            return false;
        }
        // A persisted retry at reopen can stall indefinitely without a parked
        // update failure. The lease guard above admits only between workers;
        // complete child/log and native proofs still decide whether it is safe.
        self.unpublished_allocation_source()
            || self.stalled_unpublished_reopen()
            || (self.status == SandboxStatus::Failed
                && self.failure.as_ref().is_some_and(|failure| {
                    matches!(
                        failure.class.as_str(),
                        "restore_failed" | "provisioning_failed"
                    )
                }))
    }
}
