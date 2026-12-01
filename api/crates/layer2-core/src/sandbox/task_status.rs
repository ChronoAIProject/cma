use serde::{Deserialize, Serialize};

use super::lifecycle::SandboxStatus;
use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, SandboxStatus as StoredSandboxStatus,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTaskStatus {
    NotStarted,
    Completed,
    Working,
    WaitingApproval,
    Starting,
    Paused,
    Stopped,
    Failed,
    #[default]
    Unknown,
}

impl AgentTaskStatus {
    pub fn in_sandbox(self, sandbox: &super::Sandbox) -> Self {
        self.for_sandbox_status(project_sandbox_status(sandbox.status))
    }

    fn for_sandbox_status(self, status: SandboxStatus) -> Self {
        if matches!(self, Self::Failed | Self::Stopped) {
            return self;
        }
        match status {
            SandboxStatus::Active => self,
            SandboxStatus::Paused | SandboxStatus::Pausing => Self::Paused,
            SandboxStatus::Failed => Self::Failed,
            SandboxStatus::Retiring | SandboxStatus::Retired => Self::Stopped,
            SandboxStatus::Provisioning | SandboxStatus::Reviving | SandboxStatus::Rotating => {
                Self::Starting
            }
        }
    }

    pub fn relevant(kind: &AgentLogKind) -> bool {
        matches!(
            kind,
            AgentLogKind::Created { .. }
                | AgentLogKind::TurnStarted { .. }
                | AgentLogKind::TurnCompleted { .. }
                | AgentLogKind::TurnFailed { .. }
                | AgentLogKind::TurnInterrupted { .. }
                | AgentLogKind::ConversationGap { .. }
        )
    }

    pub fn from_log(agent: &Agent, entries: &[AgentLogEntry], pending_work: bool) -> Self {
        Self::observe_log(agent, entries, pending_work).0
    }

    pub(super) fn observe_log(
        agent: &Agent,
        entries: &[AgentLogEntry],
        pending_work: bool,
    ) -> (Self, Option<u64>) {
        let latest = entries
            .iter()
            .rev()
            .find(|entry| Self::relevant(&entry.kind));
        let gap = entries
            .iter()
            .rev()
            .find(|entry| matches!(entry.kind, AgentLogKind::ConversationGap { .. }));
        (
            Self::from_latest(agent, latest, gap, pending_work),
            Self::observed_turn(agent, latest),
        )
    }

    pub fn observed_turn(agent: &Agent, latest: Option<&AgentLogEntry>) -> Option<u64> {
        let entry = latest.filter(|entry| {
            entry.agent_id == agent.id && entry.seq <= agent.conversation.last_seq
        })?;
        match entry.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. }
            | AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. }
            | AgentLogKind::TurnInterrupted { turn_sequence } => Some(turn_sequence),
            _ => None,
        }
    }

    pub fn from_latest(
        agent: &Agent,
        latest: Option<&AgentLogEntry>,
        gap: Option<&AgentLogEntry>,
        pending_work: bool,
    ) -> Self {
        match agent.status {
            AgentStatus::Starting => return Self::Starting,
            AgentStatus::Working => return Self::Working,
            AgentStatus::WaitingApproval => return Self::WaitingApproval,
            AgentStatus::Paused => return Self::Paused,
            AgentStatus::Stopped | AgentStatus::Deleted => return Self::Stopped,
            AgentStatus::Failed => return Self::Failed,
            AgentStatus::Ready => (),
        }
        if pending_work
            || agent.conversation.active_turn.is_some()
            || agent
                .conversation
                .queued_messages
                .iter()
                .any(|message| message.state != super::QueuedMessageState::Delivered)
            || agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|operation| {
                    matches!(
                        operation.state,
                        super::AgentOperationDelivery::DispatchFenced
                            | super::AgentOperationDelivery::WriteConfirmed
                            | super::AgentOperationDelivery::RecoveryRequired
                    )
                })
            || agent
                .conversation
                .first_message
                .as_ref()
                .is_some_and(|message| !message.is_terminal())
        {
            return Self::Working;
        }
        let Some(latest) = latest
            .filter(|entry| entry.agent_id == agent.id && entry.seq <= agent.conversation.last_seq)
        else {
            return Self::Unknown;
        };
        match latest.kind {
            AgentLogKind::Created { .. } => Self::NotStarted,
            AgentLogKind::TurnCompleted { turn_sequence } => {
                if gap.is_some_and(|gap| {
                    gap.agent_id == agent.id
                        && gap.seq > turn_sequence
                        && gap.seq < latest.seq
                        && matches!(gap.kind, AgentLogKind::ConversationGap { .. })
                }) {
                    return Self::Failed;
                }
                match agent
                    .conversation
                    .first_message
                    .as_ref()
                    .filter(|message| message.turn_sequence == Some(turn_sequence))
                {
                    Some(message) => match message.purpose {
                        Some(super::FirstMessagePurpose::Setup) => Self::NotStarted,
                        Some(super::FirstMessagePurpose::Task) => Self::Completed,
                        None => Self::Unknown,
                    },
                    None => Self::Completed,
                }
            }
            AgentLogKind::TurnFailed { .. } => Self::Failed,
            AgentLogKind::TurnInterrupted { .. } => Self::Stopped,
            AgentLogKind::TurnStarted { .. } => Self::Working,
            _ => Self::Unknown,
        }
    }
}

// Until the aggregate is promoted, normalize its stored status at the read
// boundary so the projection only needs the canonical states.
fn project_sandbox_status(status: StoredSandboxStatus) -> SandboxStatus {
    match status {
        StoredSandboxStatus::Provisioning | StoredSandboxStatus::Installing => {
            SandboxStatus::Provisioning
        }
        StoredSandboxStatus::Active | StoredSandboxStatus::CredentialRotating => {
            SandboxStatus::Active
        }
        StoredSandboxStatus::Pausing => SandboxStatus::Pausing,
        StoredSandboxStatus::Paused => SandboxStatus::Paused,
        StoredSandboxStatus::Reviving => SandboxStatus::Reviving,
        StoredSandboxStatus::Rotating => SandboxStatus::Rotating,
        StoredSandboxStatus::Retiring => SandboxStatus::Retiring,
        StoredSandboxStatus::Failed => SandboxStatus::Failed,
        StoredSandboxStatus::Retired => SandboxStatus::Retired,
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentTaskStatus, SandboxStatus, StoredSandboxStatus};
    use crate::sandbox::lifecycle_test_support::sandbox;

    #[test]
    fn service_credential_refresh_preserves_task_progress() {
        let mut value = sandbox();
        assert_eq!(value.status, StoredSandboxStatus::Active);
        let mut pending = value.credential.current.clone().unwrap();
        pending.generation = value.credential.next_generation().unwrap();
        pending.provider_key_id = "pending-key".into();
        value.credential.key_generation = pending.generation;
        value.credential.pending = Some(pending);
        assert!(value.credential.validate());
        for status in [AgentTaskStatus::Working, AgentTaskStatus::Completed] {
            assert_eq!(status.in_sandbox(&value), status);
        }
    }

    #[test]
    fn task_progress_projects_through_canonical_sandbox_status() {
        use AgentTaskStatus::{Failed, Paused, Starting, Stopped, Working};
        for (sandbox_status, expected) in [
            (SandboxStatus::Provisioning, Starting),
            (SandboxStatus::Active, Working),
            (SandboxStatus::Pausing, Paused),
            (SandboxStatus::Paused, Paused),
            (SandboxStatus::Reviving, Starting),
            (SandboxStatus::Rotating, Starting),
            (SandboxStatus::Retiring, Stopped),
            (SandboxStatus::Failed, Failed),
            (SandboxStatus::Retired, Stopped),
        ] {
            assert_eq!(Working.for_sandbox_status(sandbox_status), expected);
            assert_eq!(Failed.for_sandbox_status(sandbox_status), Failed);
            assert_eq!(Stopped.for_sandbox_status(sandbox_status), Stopped);
        }
    }
}
