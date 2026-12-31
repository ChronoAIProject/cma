use super::{MajorOpKind, Sandbox, SandboxStatus};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Fence offline Workspace settlement to a retained, physically stopped home.
    pub fn workspace_offline_pause_fence(&self) -> Option<u64> {
        let lease = self.operation_lease()?;
        (self.status == SandboxStatus::Paused
            && self.runtime.is_none()
            && self.in_flight_operation().is_none()
            && self.lifecycle.runtime_provision.is_none()
            && self.lifecycle.checkpoint_capture.is_none()
            && !self.retirement_archive_pending()
            && self
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .is_some()
            && matches!(
                lease.op_kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            )
            && !lease.op_id.is_empty()
            && !lease.owner_member.is_empty()
            && lease.originating_fence() > 0
            && lease.originating_fence() <= lease.op_fence)
            .then_some(lease.op_fence)
    }
}
