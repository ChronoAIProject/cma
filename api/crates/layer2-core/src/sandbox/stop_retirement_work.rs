use super::provision::RETIREMENT_STOPPED;
use super::SandboxModelError;

impl super::Sandbox {
    pub fn stop_retirement_work(
        &mut self,
        holder: &str,
        fence: u64,
    ) -> Result<(), SandboxModelError> {
        if self.status != super::SandboxStatus::Retiring || self.in_flight_operation().is_none() {
            return Err(SandboxModelError::invalid_value("sandbox.work.retirement"));
        }
        if !self.work.owns(holder, fence) {
            return Err(SandboxModelError::invalid_value("sandbox.work.retirement"));
        }
        self.work.attempts = self.work.attempts.saturating_add(1);
        self.work.lease = None;
        self.work.ready_at = RETIREMENT_STOPPED.into();
        Ok(())
    }
}
