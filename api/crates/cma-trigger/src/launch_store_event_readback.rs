//! Borrowed readback fields for the retained Launch event.

use layer2_core::trigger_domain::{LaunchBlockedReason, LaunchEvent, LaunchEventKind};

use crate::launch_store_event_log_rules::{EventField, EventReadback};

#[repr(u8)]
enum EventTag {
    Created,
    ConfirmationRecorded,
    StateChanged,
    StepChanged,
    SandboxResolved,
    SandboxReplaced,
    WorkspaceResolved,
    WorkspaceReplaced,
    AgentResolved,
    RepeatChoiceRecorded,
    RequirementChanged,
    Blocked,
    Resumed,
    Deferred,
    RetryScheduled,
    EffectReconciled,
    FirstMessageChanged,
    Failed,
    Cancelled,
    Completed,
}

#[repr(u8)]
enum BlockReasonTag {
    ConnectionRequired,
    OrchestrationPaused,
    SandboxPausedReviving,
    RecoveryRequired,
}

// formal: no decision — Project the discriminant and field of the retained reason.
fn block_reason_fields(reason: &LaunchBlockedReason) -> [EventField<'_>; 5] {
    use EventField::{Absent, Number, Text};

    let (tag, service) = match reason {
        LaunchBlockedReason::ConnectionRequired { service } => {
            (BlockReasonTag::ConnectionRequired, Text(service.as_str()))
        }
        LaunchBlockedReason::OrchestrationPaused => (BlockReasonTag::OrchestrationPaused, Absent),
        LaunchBlockedReason::SandboxPausedReviving => {
            (BlockReasonTag::SandboxPausedReviving, Absent)
        }
        LaunchBlockedReason::RecoveryRequired => (BlockReasonTag::RecoveryRequired, Absent),
    };
    [Number(tag as u64), service, Absent, Absent, Absent]
}

// formal: no decision — Borrow each field compared by the decoded LaunchEvent equality.
pub(crate) fn event_readback(event: &LaunchEvent) -> EventReadback<'_> {
    use EventField::{Absent, Number, Text};
    use LaunchEventKind::*;

    let (tag, payload) = match &event.kind {
        Created => (EventTag::Created, [Absent; 5]),
        ConfirmationRecorded => (EventTag::ConfirmationRecorded, [Absent; 5]),
        StateChanged { from, to } => (
            EventTag::StateChanged,
            [
                Number(*from as u64),
                Number(*to as u64),
                Absent,
                Absent,
                Absent,
            ],
        ),
        StepChanged { step } => (
            EventTag::StepChanged,
            [
                Number(step.key as u64),
                Number(step.status as u64),
                Text(&step.safe_detail),
                step.started_at.as_deref().map_or(Absent, Text),
                step.completed_at.as_deref().map_or(Absent, Text),
            ],
        ),
        SandboxResolved { sandbox_id, reused } => (
            EventTag::SandboxResolved,
            [
                Text(sandbox_id.as_str()),
                Number(u64::from(*reused)),
                Absent,
                Absent,
                Absent,
            ],
        ),
        SandboxReplaced {
            previous_sandbox_id,
            sandbox_id,
        } => (
            EventTag::SandboxReplaced,
            [
                Text(previous_sandbox_id.as_str()),
                Text(sandbox_id.as_str()),
                Absent,
                Absent,
                Absent,
            ],
        ),
        WorkspaceResolved {
            workspace_id,
            reused,
        } => (
            EventTag::WorkspaceResolved,
            [
                Text(workspace_id.as_str()),
                Number(u64::from(*reused)),
                Absent,
                Absent,
                Absent,
            ],
        ),
        WorkspaceReplaced {
            previous_workspace_id,
            workspace_id,
        } => (
            EventTag::WorkspaceReplaced,
            [
                Text(previous_workspace_id.as_str()),
                Text(workspace_id.as_str()),
                Absent,
                Absent,
                Absent,
            ],
        ),
        AgentResolved { agent_id, reused } => (
            EventTag::AgentResolved,
            [
                Text(agent_id.as_str()),
                Number(u64::from(*reused)),
                Absent,
                Absent,
                Absent,
            ],
        ),
        RepeatChoiceRecorded { choice } => (
            EventTag::RepeatChoiceRecorded,
            [Number(*choice as u64), Absent, Absent, Absent, Absent],
        ),
        RequirementChanged { service, state } => (
            EventTag::RequirementChanged,
            [
                Text(service.as_str()),
                Number(*state as u64),
                Absent,
                Absent,
                Absent,
            ],
        ),
        Blocked { reason } => (EventTag::Blocked, block_reason_fields(reason)),
        Resumed { reason } => (EventTag::Resumed, block_reason_fields(reason)),
        Deferred { retry_at } => (
            EventTag::Deferred,
            [Text(retry_at), Absent, Absent, Absent, Absent],
        ),
        RetryScheduled { attempt, retry_at } => (
            EventTag::RetryScheduled,
            [
                Number(u64::from(*attempt)),
                Text(retry_at),
                Absent,
                Absent,
                Absent,
            ],
        ),
        EffectReconciled { kind, result_id } => (
            EventTag::EffectReconciled,
            [
                Number(*kind as u64),
                Text(result_id),
                Absent,
                Absent,
                Absent,
            ],
        ),
        FirstMessageChanged { state } => (
            EventTag::FirstMessageChanged,
            [Number(*state as u64), Absent, Absent, Absent, Absent],
        ),
        Failed { failure } => (
            EventTag::Failed,
            [
                Text(&failure.code),
                Text(&failure.safe_detail),
                Number(u64::from(failure.retryable)),
                Text(&failure.occurred_at),
                Absent,
            ],
        ),
        Cancelled => (EventTag::Cancelled, [Absent; 5]),
        Completed => (EventTag::Completed, [Absent; 5]),
    };
    EventReadback {
        launch_id: event.launch_id.as_str(),
        sequence: event.seq,
        appended_at: &event.appended_at,
        kind: tag as u8,
        payload,
    }
}
