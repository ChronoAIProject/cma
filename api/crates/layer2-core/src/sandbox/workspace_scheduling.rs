use super::{SandboxModelError, Workspace, WorkspaceWorkLease};
use cma_operation_runner::writer::{ordinary_write, OrdinaryWrite};


pub trait WorkspaceScheduling {
    fn work_schedule(&self) -> cma_operation_runner::writer::WorkSchedule<'_>;
    fn operation_is_due(&self, now: &str) -> bool;
    fn claim_work(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError>;
}

impl WorkspaceScheduling for Workspace {
    fn work_schedule(&self) -> cma_operation_runner::writer::WorkSchedule<'_> {
        cma_operation_runner::writer::WorkSchedule {
            status: self.status,
            ready_at: &self.work.ready_at,
            lease_until: self
                .work
                .lease
                .as_ref()
                .map(|lease| lease.expires_at.as_str()),
        }
    }
    fn operation_is_due(&self, now: &str) -> bool {
        cma_operation_runner::writer::due(self.work_schedule(), now)
    }
    fn claim_work(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        if !self.operation_is_due(now) {
            return Err(SandboxModelError::invalid_value("workspace.work.lease"));
        }
        let (fence, next_fence) =
            match ordinary_write(self.work.next_fence, &holder, now, &expires_at) {
                OrdinaryWrite::Install { fence, next_fence } => (fence, next_fence),
                OrdinaryWrite::InvalidLease => {
                    return Err(SandboxModelError::invalid_value("workspace.work.lease"))
                }
                OrdinaryWrite::Exhausted => {
                    return Err(SandboxModelError::invalid_value(
                        "workspace.work.next_fence",
                    ))
                }
            };
        self.work.next_fence = next_fence;
        self.work.lease = Some(WorkspaceWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(fence)
    }
}
