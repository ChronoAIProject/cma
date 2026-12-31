use cma_conversation_domain::delivery_evidence::DeliveryStage;
use cma_conversation_domain::lifecycle_states::{AgentState, SandboxState};
use cma_conversation_domain::task_progress::{
    agent_task_progress, gap_damages_turn, has_open_task_work, inside_recorded_log,
    logged_task_progress, task_in_sandbox, CompletedTurn, TaskLogEvent, TaskProgress,
};
use serde::{Deserialize, Serialize};

use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentStatus, SandboxStatus,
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

/// Name the Sandbox status for the conversation rules, one to one.
pub(in crate::sandbox) const fn sandbox_state(status: SandboxStatus) -> SandboxState {
    match status {
        SandboxStatus::Provisioning => SandboxState::Provisioning,
        SandboxStatus::Active => SandboxState::Active,
        SandboxStatus::Pausing => SandboxState::Pausing,
        SandboxStatus::Paused => SandboxState::Paused,
        SandboxStatus::Reviving => SandboxState::Reviving,
        SandboxStatus::Rotating => SandboxState::Rotating,
        SandboxStatus::Retiring => SandboxState::Retiring,
        SandboxStatus::Failed => SandboxState::Failed,
        SandboxStatus::Retired => SandboxState::Retired,
    }
}

/// Name the Agent status for the conversation rules, one to one.
pub(in crate::sandbox) const fn agent_state(status: AgentStatus) -> AgentState {
    match status {
        AgentStatus::Starting => AgentState::Starting,
        AgentStatus::Ready => AgentState::Ready,
        AgentStatus::Working => AgentState::Working,
        AgentStatus::WaitingApproval => AgentState::WaitingApproval,
        AgentStatus::Paused => AgentState::Paused,
        AgentStatus::Stopping => AgentState::Stopping,
        AgentStatus::Stopped => AgentState::Stopped,
        AgentStatus::Restarting => AgentState::Restarting,
        AgentStatus::Deleting => AgentState::Deleting,
        AgentStatus::Failed => AgentState::Failed,
        AgentStatus::Deleted => AgentState::Deleted,
    }
}

/// Name the delivery of an operation for the conversation rules, one to one.
pub(in crate::sandbox) const fn delivery_stage(delivery: AgentOperationDelivery) -> DeliveryStage {
    match delivery {
        AgentOperationDelivery::DispatchFenced => DeliveryStage::Fenced,
        AgentOperationDelivery::WriteConfirmed => DeliveryStage::Written,
        AgentOperationDelivery::ExecutionObserved => DeliveryStage::Observed,
        AgentOperationDelivery::PreWriteFailed => DeliveryStage::NotWritten,
        AgentOperationDelivery::RecoveryRequired => DeliveryStage::Uncertain,
        AgentOperationDelivery::RuntimeLost => DeliveryStage::RuntimeLost,
    }
}

impl From<TaskProgress> for AgentTaskStatus {
    fn from(progress: TaskProgress) -> Self {
        match progress {
            TaskProgress::NotStarted => Self::NotStarted,
            TaskProgress::Completed => Self::Completed,
            TaskProgress::Working => Self::Working,
            TaskProgress::WaitingApproval => Self::WaitingApproval,
            TaskProgress::Starting => Self::Starting,
            TaskProgress::Paused => Self::Paused,
            TaskProgress::Stopped => Self::Stopped,
            TaskProgress::Failed => Self::Failed,
            TaskProgress::Unknown => Self::Unknown,
        }
    }
}

impl From<AgentTaskStatus> for TaskProgress {
    fn from(status: AgentTaskStatus) -> Self {
        match status {
            AgentTaskStatus::NotStarted => Self::NotStarted,
            AgentTaskStatus::Completed => Self::Completed,
            AgentTaskStatus::Working => Self::Working,
            AgentTaskStatus::WaitingApproval => Self::WaitingApproval,
            AgentTaskStatus::Starting => Self::Starting,
            AgentTaskStatus::Paused => Self::Paused,
            AgentTaskStatus::Stopped => Self::Stopped,
            AgentTaskStatus::Failed => Self::Failed,
            AgentTaskStatus::Unknown => Self::Unknown,
        }
    }
}

impl AgentTaskStatus {
    pub fn in_sandbox(self, sandbox: &super::Sandbox) -> Self {
        self.for_sandbox_status(sandbox.status)
    }

    fn for_sandbox_status(self, status: SandboxStatus) -> Self {
        task_in_sandbox(self.into(), sandbox_state(status)).into()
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
        let entry = latest.filter(|entry| recorded(agent, entry))?;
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
        if let Some(progress) = agent_task_progress(agent_state(agent.status)) {
            return progress.into();
        }
        let conversation = &agent.conversation;
        let queued = conversation
            .queued_messages
            .iter()
            .any(|message| message.state != super::QueuedMessageState::Delivered);
        let unconfirmed = conversation.operation.as_ref().is_some_and(|operation| {
            matches!(
                operation.state,
                super::AgentOperationDelivery::DispatchFenced
                    | super::AgentOperationDelivery::WriteConfirmed
                    | super::AgentOperationDelivery::RecoveryRequired
            )
        });
        let first = conversation.first_message.as_ref();
        if has_open_task_work(
            pending_work,
            conversation.active_turn,
            queued,
            unconfirmed,
            first.is_some_and(|message| !message.is_terminal()),
        ) {
            return Self::Working;
        }
        let Some(latest) = latest.filter(|entry| recorded(agent, entry)) else {
            return Self::Unknown;
        };
        let (event, completed) = match latest.kind {
            AgentLogKind::Created { .. } => (TaskLogEvent::Created, None),
            AgentLogKind::TurnCompleted { turn_sequence } => {
                (TaskLogEvent::TurnCompleted, Some(turn_sequence))
            }
            AgentLogKind::TurnFailed { .. } => (TaskLogEvent::TurnFailed, None),
            AgentLogKind::TurnInterrupted { .. } => (TaskLogEvent::TurnInterrupted, None),
            AgentLogKind::TurnStarted { .. } => (TaskLogEvent::TurnStarted, None),
            _ => (TaskLogEvent::Other, None),
        };
        let damaged = completed.zip(gap).is_some_and(|(turn, gap)| {
            matches!(gap.kind, AgentLogKind::ConversationGap { .. })
                && gap_damages_turn(gap.agent_id == agent.id, turn, gap.seq, latest.seq)
        });
        let purpose = first
            .filter(|message| completed.is_some() && message.turn_sequence == completed)
            .map_or(CompletedTurn::Later, |message| match message.purpose {
                Some(super::FirstMessagePurpose::Setup) => CompletedTurn::Setup,
                Some(super::FirstMessagePurpose::Task) => CompletedTurn::Task,
                None => CompletedTurn::Unnamed,
            });
        logged_task_progress(event, damaged, purpose).into()
    }
}

fn recorded(agent: &Agent, entry: &AgentLogEntry) -> bool {
    inside_recorded_log(
        entry.agent_id == agent.id,
        entry.seq,
        agent.conversation.last_seq,
    )
}

#[cfg(test)]
mod tests {
    use super::{AgentStatus, AgentTaskStatus, SandboxStatus};
    use crate::sandbox::lifecycle_test_support::{agent, sandbox};

    #[test]
    fn service_credential_refresh_preserves_task_progress() {
        let mut value = sandbox();
        assert_eq!(value.status, SandboxStatus::Active);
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

    #[test]
    fn admitted_agent_controls_take_precedence_over_pending_turn_work() {
        let mut value = agent("agt_control", "conversation-control", 1);
        for (status, expected) in [
            (AgentStatus::Stopping, AgentTaskStatus::Stopped),
            (AgentStatus::Restarting, AgentTaskStatus::Starting),
            (AgentStatus::Deleting, AgentTaskStatus::Stopped),
        ] {
            value.status = status;
            assert_eq!(AgentTaskStatus::from_log(&value, &[], true), expected);
        }
    }
}
