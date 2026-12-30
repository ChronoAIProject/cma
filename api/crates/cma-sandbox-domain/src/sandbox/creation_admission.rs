use super::{
    Agent, Sandbox, SandboxEventKind, SandboxModelError, SandboxReviveCause, SandboxStatus,
};
use crate::creation_admission_rules::{
    creation_admission_allowed, creation_restore_participant, plan_creation_admission,
    CreationAdmissionPlan,
};
use crate::lifecycle::ActiveOpLease;
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    // formal: core — Reuse the original status, stored lease and capture presence. | creation_admission_rules::creation_admission_allowed
    pub fn accepts_creation_admission(&self) -> bool {
        creation_admission_allowed(
            self.status,
            self.lifecycle.checkpoint_capture.is_some(),
            self.operation_lease(),
        )
    }

    /// Persist with the child reservation, after all admission checks succeed.
    // formal: open — The pure plan is proved. Prove the aggregate candidate frame and its called recovery and revive transitions.
    pub fn record_creation_admission(
        &mut self,
        cause: SandboxReviveCause,
        at: String,
        revive_lease: Option<ActiveOpLease>,
    ) -> Result<Option<SandboxEventKind>, SandboxModelError> {
        let plan = plan_creation_admission(
            self.status,
            self.lifecycle.checkpoint_capture.is_some(),
            self.operation_lease(),
            cause,
            revive_lease,
            self.revision,
        )?;
        let (mut next, event) = match plan {
            CreationAdmissionPlan::Resume => {
                self.cancel_recovery_pause(&at)?;
                return Ok(None);
            }
            CreationAdmissionPlan::Revive(lease) => {
                let mut next = self.clone();
                next.begin_revive(at.clone(), lease)?;
                let event = SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Paused,
                    to: SandboxStatus::Reviving,
                };
                (next, Some(event))
            }
            CreationAdmissionPlan::Refresh { revision } => {
                let mut next = self.clone();
                next.revision = revision;
                next.updated_at.clone_from(&at);
                (next, None)
            }
        };
        next.last_activity_at = at;
        next.validate()?;
        *self = next;
        Ok(event)
    }

    /// Only Agents with published runtime identity participate in retained Home recovery.
    // formal: core — Use the original Home recovery presence, status and stop request presence. | creation_admission_rules::creation_restore_participant
    pub fn restores_agent(&self, agent: &Agent) -> bool {
        creation_restore_participant(
            self.retained_home_recovery().is_some(),
            agent.status,
            agent.requested_stop_reason.is_some(),
        )
    }
}
