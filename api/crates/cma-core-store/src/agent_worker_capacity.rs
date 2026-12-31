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

/// What the publication's own evidence allows.
struct Allowed {
    reserve: AppendCapacity,
    failure: bool,
    stop: bool,
}

// formal: core — Answer the three reserve questions from one copy of the stored Agent and the proposed mutation. | Layer 2 Agent, mutation and log types | Copy each receipt, debt and log entry in order under its own name, derive the Open key of the stored operation, and name the exact capacity failure class. | agent_worker_capacity::rules::publication_reserve
fn allowed<'a>(
    current: &'a Agent,
    mutation: &'a AgentWorkMutation,
    operation: Option<MajorOpKind>,
) -> Allowed {
    let next = &mutation.agent;
    let effect = |effect: AgentEffect| match effect {
        AgentEffect::AddWorktree => CapacityEffect::AddWorktree,
        AgentEffect::MaterializeHome => CapacityEffect::MaterializeHome,
        AgentEffect::OpenConversation => CapacityEffect::OpenConversation,
        AgentEffect::CloseProcess => CapacityEffect::CloseProcess,
        AgentEffect::RemoveHome => CapacityEffect::RemoveHome,
        AgentEffect::RemoveWorktree => CapacityEffect::RemoveWorktree,
    };
    let receipt = |receipt: &'a AgentWorkReceipt| CapacityReceipt {
        effect: effect(receipt.effect),
        operation: &receipt.operation_id,
        request: &receipt.request_sha256,
        completed_at: &receipt.completed_at,
    };
    let failure = |failure: &'a TypedFailure| CapacityFailure {
        class: &failure.class,
        detail: &failure.detail,
    };
    let stage = |stage: AgentPreparationStage| match stage {
        AgentPreparationStage::WaitForWorkspace => CapacityStage::WaitForWorkspace,
        AgentPreparationStage::AddWorktree => CapacityStage::AddWorktree,
        AgentPreparationStage::MaterializeHome => CapacityStage::MaterializeHome,
        AgentPreparationStage::InstallSkill => CapacityStage::InstallSkill,
        AgentPreparationStage::OpenConversation => CapacityStage::OpenConversation,
        AgentPreparationStage::PublishReady => CapacityStage::PublishReady,
    };
    let skill = |status: AgentSkillInstallStatus| match status {
        AgentSkillInstallStatus::Pending => CapacitySkill::Pending,
        AgentSkillInstallStatus::Installed => CapacitySkill::Installed,
        AgentSkillInstallStatus::Failed => CapacitySkill::Failed,
    };
    let delivery = |state: FirstMessageDelivery| match state {
        FirstMessageDelivery::Queued => Delivery::Queued,
        FirstMessageDelivery::DispatchFenced => Delivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => Delivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => Delivery::ExecutionObserved,
        FirstMessageDelivery::Completed => Delivery::Completed,
        FirstMessageDelivery::Failed => Delivery::Failed,
        FirstMessageDelivery::RecoveryRequired => Delivery::RecoveryRequired,
    };
    let log = |kind: &'a AgentLogKind| match kind {
        AgentLogKind::InitialPreparationFailed {
            stage: reached,
            failure: reported,
        } => CapacityLog::PreparationFailed {
            stage: stage(*reached),
            failure: failure(reported),
        },
        AgentLogKind::LifecycleCapacityExhausted { failure: reported } => {
            CapacityLog::CapacityExhausted {
                failure: failure(reported),
            }
        }
        AgentLogKind::TurnInterrupted { .. } => CapacityLog::TurnInterrupted,
        AgentLogKind::FirstMessageChanged { state, .. } => CapacityLog::FirstMessageChanged {
            state: delivery(*state),
        },
        AgentLogKind::Stopped { reason } => CapacityLog::Stopped { reason },
        AgentLogKind::Deleted => CapacityLog::Deleted,
        _ => CapacityLog::Other,
    };
    let event = match mutation.sandbox_event.as_ref() {
        None => CapacityEvent::Absent,
        Some(SandboxEventKind::AgentStatusChanged { agent_id, from, to }) => {
            CapacityEvent::StatusChanged {
                agent: agent_id.as_str(),
                from: *from,
                to: *to,
            }
        }
        Some(SandboxEventKind::AgentDeleted { agent_id }) => CapacityEvent::Deleted {
            agent: agent_id.as_str(),
        },
        Some(_) => CapacityEvent::Other,
    };
    let receipts: Vec<_> = current.work.receipts.iter().map(receipt).collect();
    let next_receipts: Vec<_> = next.work.receipts.iter().map(receipt).collect();
    let debts: Vec<_> = current
        .work
        .cleanup_debt
        .iter()
        .map(|debt| CapacityDebt {
            effect: effect(debt.effect),
            operation: &debt.operation_id,
            request: debt.request_sha256.as_bytes(),
        })
        .collect();
    let logs: Vec<_> = mutation.agent_logs.iter().map(log).collect();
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
        next_failure: next.failure.as_ref().map(failure),
        next_debts: next.work.cleanup_debt.len(),
        next_cleanup_deferred: next.work.cleanup_not_before.is_some(),
        next_last_skill: next.work.live_skills.last().map(|last| skill(last.status)),
        next_work_leased: next.work.lease.is_some(),
        updated_at: &next.updated_at,
        stop_reason: next.stop_reason.as_ref().map(|reason| reason.as_str()),
        stopped_at: next.stopped_at.as_deref(),
        deleted_at: next.deleted_at.as_deref(),
        holder: &mutation.holder,
        fence: mutation.fence,
        appended_at: &mutation.appended_at,
        logs: &logs,
        event,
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
