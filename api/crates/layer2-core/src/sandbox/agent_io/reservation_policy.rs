use std::time::{Duration, SystemTime};

use crate::resource_access::{ResourceCapability, ResourceOwner, ResourcePolicyRecord};
use crate::rfc3339_at;
use crate::sandbox::{Agent, AgentStatus, Sandbox, SandboxStatus};

use super::{
    validate_command_reservation, AgentCommand, AgentCommandPolicy as _, AgentInputOrder,
    CommandLedgerError, CommandReservation,
};

/// What a caller must be allowed to do for a command.
#[doc(hidden)]
pub fn command_capability(command: &AgentCommand) -> ResourceCapability {
    match command {
        AgentCommand::Message { .. } => ResourceCapability::Interact,
        AgentCommand::Steer { .. } | AgentCommand::Interrupt => ResourceCapability::OperateAgent,
        AgentCommand::AnswerApproval { .. } => ResourceCapability::ResolveApproval,
    }
}

/// How long an ordinary command waits for its dispatch.
#[doc(hidden)]
pub const COMMAND_QUEUE_LIFETIME: Duration = Duration::from_secs(300);
const REVIVAL_QUEUE_LIFETIME: Duration = Duration::from_secs(540);
const ACTIVE_TURN_QUEUE_LIFETIME: Duration = Duration::from_secs(1_800);

impl CommandReservation {
    #[doc(hidden)]
    pub fn with_admission_queue_deadline(mut self, agent: &Agent) -> Self {
        if self.binding.is_some() || self.envelope.has_startup_command_authority() {
            return self;
        }
        let lifetime = match self.parent.status {
            SandboxStatus::Paused | SandboxStatus::Reviving
                if self.envelope.is_interactive_followup() =>
            {
                REVIVAL_QUEUE_LIFETIME
            }
            SandboxStatus::Active
                if agent.status == AgentStatus::Working
                    && agent.conversation.active_turn.is_some()
                    && self.envelope.is_ordinary_append() =>
            {
                ACTIVE_TURN_QUEUE_LIFETIME
            }
            _ => return self,
        };
        let Some(start) = crate::seconds_from_rfc3339(&self.admitted_at) else {
            return self;
        };
        let admitted = SystemTime::UNIX_EPOCH + Duration::from_secs(start);
        if self.queue_deadline == rfc3339_at(admitted + COMMAND_QUEUE_LIFETIME) {
            self.queue_deadline = rfc3339_at(admitted + lifetime);
        }
        self
    }

    #[doc(hidden)]
    pub fn is_ordinary_append(&self) -> bool {
        self.binding.is_none()
            && self.envelope.continuation.is_none()
            && matches!(
                &self.envelope.command,
                AgentCommand::Message { order: AgentInputOrder::Append, input, .. }
                    if input.external_event().is_none()
            )
    }

    /// Only an unpinned append can follow output on the same live turn.
    /// All other observations, including the parent guard, remain exact.
    pub fn validate_retained_append(
        &self,
        observed: &Agent,
        current: &Agent,
        parent: &Sandbox,
    ) -> Result<(), CommandLedgerError> {
        if self.expected_agent_revision == observed.revision
            && self.is_ordinary_append()
            && parent.status == SandboxStatus::Active
            && observed.same_turn_progress(current)
        {
            let mut advanced = self.clone();
            advanced.expected_agent_revision = current.revision;
            return validate_command_reservation(&advanced, current, parent);
        }
        validate_command_reservation(self, current, parent)
    }
}

/// Run under the same store lock/transaction as command reservation and the
/// parent write fence. Missing policy is explicitly personal; a matching raw
/// subject cannot convert an organization into personal command authority.
pub fn validate_command_reservation_policy(
    request: &CommandReservation,
    parent: &Sandbox,
    policy: Option<&ResourcePolicyRecord>,
) -> Result<(), CommandLedgerError> {
    let owner = match policy {
        Some(policy) => {
            policy
                .personal_owner_of(parent)
                .map_err(|_| CommandLedgerError::Corrupt)?;
            policy.owner.clone()
        }
        None => ResourceOwner::Person {
            subject: parent.owner.clone(),
        },
    };
    if request.envelope.owner != owner {
        return Err(CommandLedgerError::NotFound);
    }
    if request.policy.sandbox_id != parent.id
        || request.policy.sandbox_created_at != parent.created_at
        || request.policy.policy_revision != policy.map_or(0, |policy| policy.revision)
    {
        return Err(CommandLedgerError::Conflict);
    }
    if let Some(audit) = &request.admission_audit {
        audit.validate().map_err(|_| CommandLedgerError::Invalid)?;
        if audit.actor != request.envelope.actor
            || audit.owner != owner
            || audit.target
                != (crate::resource_access::ResourceTarget::Agent {
                    agent_id: request.envelope.agent_id.clone(),
                })
            || audit.sandbox_id != request.policy.sandbox_id
            || audit.sandbox_created_at != request.policy.sandbox_created_at
            || audit.policy_revision != request.policy.policy_revision
            || audit.capability != command_capability(&request.envelope.command)
        {
            return Err(CommandLedgerError::Invalid);
        }
    }
    Ok(())
}
