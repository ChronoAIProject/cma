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

/// Plain evidence copied once from the stored Agent and the proposed mutation.
struct Evidence<'a> {
    receipts: Vec<CapacityReceipt<'a>>,
    next_receipts: Vec<CapacityReceipt<'a>>,
    debts: Vec<CapacityDebt<'a>>,
    logs: Vec<CapacityLog<'a>>,
    open_operation: Option<String>,
}

impl<'a> Evidence<'a> {
    // formal: no decision — Copy each receipt, debt and log entry in order and derive the Open key of the stored operation.
    fn read(current: &'a Agent, mutation: &'a AgentWorkMutation) -> Self {
        Self {
            receipts: current.work.receipts.iter().map(receipt).collect(),
            next_receipts: mutation.agent.work.receipts.iter().map(receipt).collect(),
            debts: current
                .work
                .cleanup_debt
                .iter()
                .map(|debt| CapacityDebt {
                    effect: effect(debt.effect),
                    operation: &debt.operation_id,
                    request: debt.request_sha256.as_bytes(),
                })
                .collect(),
            logs: mutation.agent_logs.iter().map(log).collect(),
            open_operation: current.operation_lease().map(|lease| {
                lease
                    .effect_keys(current.id.as_str())
                    .supervisor_operation_key("open_agent_complete")
                    .as_str()
                    .to_owned()
            }),
        }
    }

    // formal: no decision — Borrow every compared field of the stored Agent and the proposed mutation under its own name.
    fn publication(
        &'a self,
        current: &'a Agent,
        mutation: &'a AgentWorkMutation,
    ) -> CapacityPublication<'a> {
        let next = &mutation.agent;
        CapacityPublication {
            status: current.status,
            attempts: current.work.attempts,
            lease: current.operation_lease(),
            requested_stop: current.requested_stop_reason.as_ref().map(|r| r.as_str()),
            receipts: &self.receipts,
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
                open_operation: self.open_operation.as_deref(),
                debts: &self.debts,
                opened: current.work.original_open.is_some(),
                resolved_skills: current.work.resolved_skills.as_ref().map(Vec::len),
            },
            agent: next.id.as_str(),
            next_status: next.status,
            next_attempts: next.work.attempts,
            next_lease: next.operation_lease(),
            next_requested_stop: next.requested_stop_reason.as_ref().map(|r| r.as_str()),
            next_receipts: &self.next_receipts,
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
            logs: &self.logs,
            event: event(mutation.sandbox_event.as_ref()),
        }
    }
}

// formal: core — Select the reserve that this publication's own evidence allows. | Layer 2 Agent, mutation and log types | Copy the stored and proposed fields once and name the exact capacity failure class. | agent_worker_capacity::rules::publication_reserve
pub fn publication_capacity(current: &Agent, mutation: &AgentWorkMutation) -> AppendCapacity {
    // The transaction proves that a cleanup marker has not already been
    // appended at this step. Subsequent retries carry no log entries.
    let evidence = Evidence::read(current, mutation);
    publication_reserve(
        &evidence.publication(current, mutation),
        AGENT_LOG_CAPACITY_FAILURE,
    )
}

// formal: core — Accept the exact capacity failure of the supplied stored operation. | Layer 2 Agent, mutation and log types | Copy the stored and proposed fields once and name the exact capacity failure class. | agent_worker_capacity::rules::capacity_failure_evidence
pub fn capacity_failure_evidence_matches(
    current: &Agent,
    mutation: &AgentWorkMutation,
    operation: Option<MajorOpKind>,
) -> bool {
    let evidence = Evidence::read(current, mutation);
    capacity_failure_evidence(
        &evidence.publication(current, mutation),
        operation,
        AGENT_LOG_CAPACITY_FAILURE,
    )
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
    let evidence = Evidence::read(current, mutation);
    stop_may_use_delete(&evidence.publication(current, mutation))
}

// formal: no decision — Rename each stored effect to its proof variant.
fn effect(effect: AgentEffect) -> CapacityEffect {
    match effect {
        AgentEffect::AddWorktree => CapacityEffect::AddWorktree,
        AgentEffect::MaterializeHome => CapacityEffect::MaterializeHome,
        AgentEffect::OpenConversation => CapacityEffect::OpenConversation,
        AgentEffect::CloseProcess => CapacityEffect::CloseProcess,
        AgentEffect::RemoveHome => CapacityEffect::RemoveHome,
        AgentEffect::RemoveWorktree => CapacityEffect::RemoveWorktree,
    }
}

// formal: no decision — Borrow all four stored receipt fields.
fn receipt(receipt: &AgentWorkReceipt) -> CapacityReceipt<'_> {
    CapacityReceipt {
        effect: effect(receipt.effect),
        operation: &receipt.operation_id,
        request: &receipt.request_sha256,
        completed_at: &receipt.completed_at,
    }
}

// formal: no decision — Borrow the class and detail of the stored failure.
fn failure(failure: &TypedFailure) -> CapacityFailure<'_> {
    CapacityFailure {
        class: &failure.class,
        detail: &failure.detail,
    }
}

// formal: no decision — Rename each preparation step to its proof variant.
fn stage(stage: AgentPreparationStage) -> CapacityStage {
    match stage {
        AgentPreparationStage::WaitForWorkspace => CapacityStage::WaitForWorkspace,
        AgentPreparationStage::AddWorktree => CapacityStage::AddWorktree,
        AgentPreparationStage::MaterializeHome => CapacityStage::MaterializeHome,
        AgentPreparationStage::InstallSkill => CapacityStage::InstallSkill,
        AgentPreparationStage::OpenConversation => CapacityStage::OpenConversation,
        AgentPreparationStage::PublishReady => CapacityStage::PublishReady,
    }
}

// formal: no decision — Rename each skill installation status to its proof variant.
fn skill(status: AgentSkillInstallStatus) -> CapacitySkill {
    match status {
        AgentSkillInstallStatus::Pending => CapacitySkill::Pending,
        AgentSkillInstallStatus::Installed => CapacitySkill::Installed,
        AgentSkillInstallStatus::Failed => CapacitySkill::Failed,
    }
}

// formal: no decision — Rename each first-message delivery state to its proof variant.
fn delivery(state: FirstMessageDelivery) -> Delivery {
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

// formal: no decision — Rename the compared log kinds with their stored fields and mark every other kind as foreign.
fn log(kind: &AgentLogKind) -> CapacityLog<'_> {
    match kind {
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
    }
}

// formal: no decision — Rename the two Agent lifecycle events and mark every other event as foreign.
fn event(event: Option<&SandboxEventKind>) -> CapacityEvent<'_> {
    match event {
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
    }
}
