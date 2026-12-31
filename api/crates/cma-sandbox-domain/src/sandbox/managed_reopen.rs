use super::Sandbox;
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn managed_reopen(&self) -> bool {
        self.managed_runtime_lane().is_some()
            && self.in_flight_operation().is_some_and(|lease| {
                (matches!(
                    lease.op_kind,
                    MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
                ) && lease.phase == OpExecPhase::Executing)
                    || (lease.op_kind == MajorOpKind::UpdateSandboxImage
                        && lease.phase == OpExecPhase::FencingRollback
                        && self.open_runtime_update_request().is_some_and(|request| {
                            request.started_at.is_some() && request.failure.is_some()
                        }))
            })
            && self.runtime.as_ref().is_some_and(|binding| {
                binding.boot_id.is_some()
                    && binding.provision_generation
                        == Some(self.lifecycle.runtime_generation_high_water)
                    && self.retained_home_recovery().is_some_and(|home| {
                        self.lifecycle.runtime_generation_high_water > home.source_generation
                            && home.validate_for(self).is_ok()
                    })
            })
    }
}
