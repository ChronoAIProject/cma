//! Evidence-gated access to the agent log's terminal reserves.

use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as Delivery;
use layer2_core::sandbox::store::{AgentWorkMutation, AGENT_LOG_CAPACITY_FAILURE};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind, Agent, AgentEffect, AgentLogKind, AgentOrigin, AgentPreparationStage,
    AgentSkillInstallStatus, AgentWorkReceipt, FirstMessageDelivery, SandboxEventKind,
    TypedFailure,
};

use crate::agent_log_segments::writer_plan::AppendCapacity;

pub mod rules;
use rules::{
    capacity_failure_evidence, publication_reserve, stop_may_use_delete, CapacityDebt,
    CapacityEffect, CapacityEvent, CapacityFailure, CapacityLog, CapacityPreparation,
    CapacityPublication, CapacityReceipt, CapacitySkill, CapacityStage,
};

// Layer 2 declares these enums, so the verifier cannot see them. Each function below renames
// their variants one by one and decides nothing else.
impl From<AgentEffect> for CapacityEffect {
    // formal: blocked — Give each stored effect its rule value. | Layer 2 effect | The verifier does not see the value; the test names every one. | agent_worker_capacity::every_layer_2_value_keeps_its_name
    fn from(value: AgentEffect) -> Self {
        match value {
            AgentEffect::AddWorktree => Self::AddWorktree,
            AgentEffect::MaterializeHome => Self::MaterializeHome,
            AgentEffect::OpenConversation => Self::OpenConversation,
            AgentEffect::CloseProcess => Self::CloseProcess,
            AgentEffect::RemoveHome => Self::RemoveHome,
            AgentEffect::RemoveWorktree => Self::RemoveWorktree,
        }
    }
}

impl From<AgentPreparationStage> for CapacityStage {
    // formal: blocked — Give each preparation step its rule value. | Layer 2 preparation step | The verifier does not see the value; the test names every one. | agent_worker_capacity::every_layer_2_value_keeps_its_name
    fn from(value: AgentPreparationStage) -> Self {
        match value {
            AgentPreparationStage::WaitForWorkspace => Self::WaitForWorkspace,
            AgentPreparationStage::AddWorktree => Self::AddWorktree,
            AgentPreparationStage::MaterializeHome => Self::MaterializeHome,
            AgentPreparationStage::InstallSkill => Self::InstallSkill,
            AgentPreparationStage::OpenConversation => Self::OpenConversation,
            AgentPreparationStage::PublishReady => Self::PublishReady,
        }
    }
}

impl From<AgentSkillInstallStatus> for CapacitySkill {
    // formal: blocked — Give each skill installation status its rule value. | Layer 2 skill status | The verifier does not see the value; the test names every one. | agent_worker_capacity::every_layer_2_value_keeps_its_name
    fn from(value: AgentSkillInstallStatus) -> Self {
        match value {
            AgentSkillInstallStatus::Pending => Self::Pending,
            AgentSkillInstallStatus::Installed => Self::Installed,
            AgentSkillInstallStatus::Failed => Self::Failed,
        }
    }
}

// formal: blocked — Give each delivery state of a first message its Sandbox Domain value. | Layer 2 delivery state | The verifier does not see the value; the test names every one. | agent_worker_capacity::every_layer_2_value_keeps_its_name
pub fn first_delivery(state: FirstMessageDelivery) -> Delivery {
    match state {
        FirstMessageDelivery::Queued => Delivery::Queued,
        FirstMessageDelivery::DispatchFenced => Delivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => Delivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => Delivery::ExecutionObserved,
        FirstMessageDelivery::Completed => Delivery::Completed,
        FirstMessageDelivery::Failed => Delivery::Failed,
        FirstMessageDelivery::RecoveryRequired => Delivery::RecoveryRequired,
    }
}

impl<'a> From<&'a TypedFailure> for CapacityFailure<'a> {
    // formal: blocked — Borrow the class and the detail of a failure. | Layer 2 failure | Both texts are borrowed unchanged. | agent_worker_capacity::each_read_entry_keeps_its_evidence
    fn from(failure: &'a TypedFailure) -> Self {
        Self {
            class: &failure.class,
            detail: &failure.detail,
        }
    }
}

impl<'a> From<&'a AgentLogKind> for CapacityLog<'a> {
    // formal: blocked — Borrow the evidence of the six terminal log entries; every other entry has none. | Layer 2 log entry | The verifier does not see the entry; the test names the evidence of every entry. | agent_worker_capacity::each_read_entry_keeps_its_evidence
    fn from(entry: &'a AgentLogKind) -> Self {
        match entry {
            AgentLogKind::InitialPreparationFailed { stage, failure } => Self::PreparationFailed {
                stage: (*stage).into(),
                failure: failure.into(),
            },
            AgentLogKind::LifecycleCapacityExhausted { failure } => Self::CapacityExhausted {
                failure: failure.into(),
            },
            AgentLogKind::TurnInterrupted { .. } => Self::TurnInterrupted,
            AgentLogKind::FirstMessageChanged { state, .. } => Self::FirstMessageChanged {
                state: first_delivery(*state),
            },
            AgentLogKind::Stopped { reason } => Self::Stopped { reason },
            AgentLogKind::Deleted => Self::Deleted,
            _ => Self::Other,
        }
    }
}

impl<'a> From<Option<&'a SandboxEventKind>> for CapacityEvent<'a> {
    // formal: blocked — Borrow the Agent and the two states that an event names; every other event has none. | Layer 2 Sandbox event | The verifier does not see the event; the test names every event. | agent_worker_capacity::each_read_entry_keeps_its_evidence
    fn from(event: Option<&'a SandboxEventKind>) -> Self {
        match event {
            None => Self::Absent,
            Some(SandboxEventKind::AgentStatusChanged { agent_id, from, to }) => {
                Self::StatusChanged {
                    agent: agent_id.as_str(),
                    from: *from,
                    to: *to,
                }
            }
            Some(SandboxEventKind::AgentDeleted { agent_id }) => Self::Deleted {
                agent: agent_id.as_str(),
            },
            Some(_) => Self::Other,
        }
    }
}

/// What the publication's own evidence allows.
struct Allowed {
    reserve: AppendCapacity,
    failure: bool,
    stop: bool,
}

// formal: core — Answer the three reserve questions from one copy of the stored Agent and the proposed mutation. | Layer 2 Agent, mutation and log types | Copy each receipt, debt and log entry in order, derive the Open key of the stored operation, and name the exact capacity failure class. | agent_worker_capacity::rules::publication_reserve
fn allowed<'a>(
    current: &'a Agent,
    mutation: &'a AgentWorkMutation,
    operation: Option<MajorOpKind>,
) -> Allowed {
    let next = &mutation.agent;
    let receipt = |receipt: &'a AgentWorkReceipt| CapacityReceipt {
        effect: receipt.effect.into(),
        operation: &receipt.operation_id,
        request: &receipt.request_sha256,
        completed_at: &receipt.completed_at,
    };
    let receipts: Vec<_> = current.work.receipts.iter().map(receipt).collect();
    let next_receipts: Vec<_> = next.work.receipts.iter().map(receipt).collect();
    let debts: Vec<_> = current
        .work
        .cleanup_debt
        .iter()
        .map(|debt| CapacityDebt {
            effect: debt.effect.into(),
            operation: &debt.operation_id,
            request: debt.request_sha256.as_bytes(),
        })
        .collect();
    let logs: Vec<_> = mutation.agent_logs.iter().map(Into::into).collect();
    let open_operation = current.operation_lease().map(|lease| {
        lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str()
            .to_owned()
    });
    let publication = CapacityPublication {
        status: current.status,
        attempts: current.work.attempts,
        lease: current.operation_lease(),
        requested_stop: current.requested_stop_reason.as_ref().map(|r| r.as_str()),
        receipts: &receipts,
        preparation: CapacityPreparation {
            lifecycle_origin: matches!(current.origin, AgentOrigin::Lifecycle { .. }),
            warm_conversation: current.work.warm_conversation_id.is_some(),
            live_skills: current.work.live_skills.len(),
            conversation: current.conversation.conversation_id.is_some(),
            runtime_generation: current.conversation.runtime_generation,
            active_turn: current.conversation.active_turn,
            operation: current.conversation.operation.is_some(),
            queued_messages: current.conversation.queued_messages.len(),
            ready: current.ready_at.is_some(),
            open_operation: open_operation.as_deref(),
            debts: &debts,
            opened: current.work.original_open.is_some(),
            resolved_skills: current.work.resolved_skills.as_ref().map(Vec::len),
        },
        agent: next.id.as_str(),
        next_status: next.status,
        next_attempts: next.work.attempts,
        next_lease: next.operation_lease(),
        next_requested_stop: next.requested_stop_reason.as_ref().map(|r| r.as_str()),
        next_receipts: &next_receipts,
        next_failure: next.failure.as_ref().map(Into::into),
        next_debts: next.work.cleanup_debt.len(),
        next_cleanup_deferred: next.work.cleanup_not_before.is_some(),
        next_last_skill: next.work.live_skills.last().map(|last| last.status.into()),
        next_work_leased: next.work.lease.is_some(),
        updated_at: &next.updated_at,
        stop_reason: next.stop_reason.as_ref().map(|reason| reason.as_str()),
        stopped_at: next.stopped_at.as_deref(),
        deleted_at: next.deleted_at.as_deref(),
        holder: &mutation.holder,
        fence: mutation.fence,
        appended_at: &mutation.appended_at,
        logs: &logs,
        event: mutation.sandbox_event.as_ref().into(),
    };
    Allowed {
        reserve: publication_reserve(&publication, AGENT_LOG_CAPACITY_FAILURE),
        failure: capacity_failure_evidence(&publication, operation, AGENT_LOG_CAPACITY_FAILURE),
        stop: stop_may_use_delete(&publication),
    }
}

// formal: core — Select the reserve that this publication's own evidence allows. | Layer 2 Agent, mutation and log types | Copy the stored and proposed fields once and name the exact capacity failure class. | agent_worker_capacity::rules::publication_reserve
pub fn publication_capacity(current: &Agent, mutation: &AgentWorkMutation) -> AppendCapacity {
    // The transaction proves that a cleanup marker has not already been
    // appended at this step. Subsequent retries carry no log entries.
    allowed(current, mutation, None).reserve
}

// formal: core — Accept the exact capacity failure of the supplied stored operation. | Layer 2 Agent, mutation and log types | Copy the stored and proposed fields once and name the exact capacity failure class. | agent_worker_capacity::rules::capacity_failure_evidence
pub fn capacity_failure_evidence_matches(
    current: &Agent,
    mutation: &AgentWorkMutation,
    operation: Option<MajorOpKind>,
) -> bool {
    allowed(current, mutation, operation).failure
}

/// Owner-requested stop is a prerequisite for deletion of a live Agent. Only
/// its validated finite completions (or single bounded retry marker) may cross
/// the stop ceiling; ordinary work and conversation settlement never may.
///
/// The final terminal write is unreachable unless its preceding cleanup steps
/// can also complete. Only finite, forward progress gets this headroom; retry
/// records must not consume the reserve indefinitely. The transaction validates
/// the full publication, including close receipts and parent absence proofs,
/// before selecting capacity here.
// formal: core — Let only the requested Stop's own completion, cleanup step or empty retry use the Delete reserve. | Layer 2 Agent, mutation and log types | Copy the stored and proposed fields once. | agent_worker_capacity::rules::stop_may_use_delete
pub fn stop_can_use_delete_reserve(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    allowed(current, mutation, None).stop
}
