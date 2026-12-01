use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::store::WorkspaceAdmissionKind;
use super::{
    Agent, AgentStatus, Sandbox, SandboxEventKind, SandboxModelError, SandboxReviveCause,
    SandboxStatus,
};

impl WorkspaceAdmissionKind {
    pub fn accepts(self, sandbox: &Sandbox) -> bool {
        match self {
            Self::Manual | Self::Trigger | Self::Lifecycle => sandbox.accepts_creation_admission(),
            Self::SandboxProfile => matches!(
                &sandbox.origin,
                super::SandboxOrigin::Lifecycle { operation_id }
                    if sandbox.accepts_lifecycle_bootstrap(operation_id)
            ),
        }
    }
}

impl Sandbox {
    pub fn accepts_creation_admission(&self) -> bool {
        matches!(self.status, SandboxStatus::Active | SandboxStatus::Paused)
            || (self.status == SandboxStatus::Reviving
                && self.operation_lease().is_some_and(|lease| {
                    lease.op_kind == MajorOpKind::ReviveSandbox
                        && lease.phase == OpExecPhase::Executing
                }))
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
            next.validate_revive_lease(&lease)?;
            next.lifecycle.home_recovery =
                Some(next.lifecycle.select_home_recovery()?.ok_or_else(|| {
                    SandboxModelError::invalid_value("sandbox.creation_admission.home")
                })?);
            next.transition(SandboxStatus::Reviving, at.clone(), None)?;
            next.hydrate_operation_lease(Some(lease));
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

    pub(super) fn validate_revive_lease(
        &self,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
            .expect("the fixed lease duration fits in i64");
        let expected = lease
            .lease_until_ms
            .checked_sub(duration)
            .filter(|time| *time >= 0)
            .and_then(|admitted_at| {
                ActiveOpLease::successor(
                    self.operation_lease(),
                    lease.op_id.clone(),
                    MajorOpKind::ReviveSandbox,
                    lease.owner_member.clone(),
                    admitted_at,
                )
            });
        if expected.as_ref() != Some(lease) {
            return Err(SandboxModelError::invalid_value("sandbox.operation_lease"));
        }
        Ok(())
    }

    /// Only Agents with published runtime identity participate in retained Home recovery.
    pub fn restores_agent(&self, agent: &Agent) -> bool {
        self.retained_home_recovery().is_some()
            && agent.status.is_live()
            && agent.status != AgentStatus::Starting
            && agent.requested_stop_reason.is_none()
    }
}
