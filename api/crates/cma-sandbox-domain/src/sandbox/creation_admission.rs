use super::{
    Agent, AgentStatus, Sandbox, SandboxEventKind, SandboxModelError, SandboxReviveCause,
    SandboxStatus,
};
use crate::lifecycle::{ActiveOpLease, OpExecPhase};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn accepts_creation_admission(&self) -> bool {
        self.lifecycle.checkpoint_capture.is_none()
            && (matches!(self.status, SandboxStatus::Active | SandboxStatus::Paused)
                || (self.status == SandboxStatus::Reviving
                    && self
                        .in_flight_operation()
                        .is_some_and(|lease| lease.phase == OpExecPhase::Executing)))
    }

    /// Persist with the child reservation, after all admission checks succeed.
    pub fn record_creation_admission(
        &mut self,
        cause: SandboxReviveCause,
        at: String,
        revive_lease: Option<ActiveOpLease>,
    ) -> Result<Option<SandboxEventKind>, SandboxModelError> {
        if !self.accepts_creation_admission()
            || !matches!(
                cause,
                SandboxReviveCause::WorkspaceCreation
                    | SandboxReviveCause::AgentCreation
                    | SandboxReviveCause::TriggerLaunch
            )
        {
            return Err(SandboxModelError::invalid_value(
                "sandbox.creation_admission",
            ));
        }
        if self.status != SandboxStatus::Paused && revive_lease.is_some() {
            return Err(SandboxModelError::invalid_value(
                "sandbox.creation_admission",
            ));
        }
        if self.status == SandboxStatus::Reviving {
            self.cancel_recovery_pause(&at)?;
            return Ok(None);
        }
        let mut next = self.clone();
        let event = if next.status == SandboxStatus::Paused {
            let lease = revive_lease
                .ok_or_else(|| SandboxModelError::invalid_value("sandbox.creation_admission"))?;
            next.begin_revive(at.clone(), lease)?;
            Some(SandboxEventKind::StatusChanged {
                from: SandboxStatus::Paused,
                to: SandboxStatus::Reviving,
            })
        } else {
            next.revision = next
                .revision
                .checked_add(1)
                .ok_or_else(|| SandboxModelError::invalid_value("sandbox.revision"))?;
            next.updated_at.clone_from(&at);
            None
        };
        next.last_activity_at = at;
        next.validate()?;
        *self = next;
        Ok(event)
    }

    /// Only Agents with published runtime identity participate in retained Home recovery.
    pub fn restores_agent(&self, agent: &Agent) -> bool {
        self.retained_home_recovery().is_some()
            && agent.status.is_live()
            && agent.status != AgentStatus::Starting
            && agent.requested_stop_reason.is_none()
    }
}
