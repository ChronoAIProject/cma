//! Choose the Agent log reserve from the evidence in one worker publication.

use crate::agent_log_segments::writer_plan::capacity::AppendCapacity;
use crate::rules::lower_hex_64;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Durable effect named by a receipt or an unresolved cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityEffect {
    AddWorktree,
    MaterializeHome,
    OpenConversation,
    CloseProcess,
    RemoveHome,
    RemoveWorktree,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CapacityReceipt<'a> {
    pub effect: CapacityEffect,
    pub operation: &'a str,
    pub request: &'a str,
    pub completed_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CapacityDebt<'a> {
    pub effect: CapacityEffect,
    pub operation: &'a str,
    pub request: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CapacityFailure<'a> {
    pub class: &'a str,
    pub detail: &'a str,
}

/// Initial preparation step named by a startup failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityStage {
    WaitForWorkspace,
    AddWorktree,
    MaterializeHome,
    InstallSkill,
    OpenConversation,
    PublishReady,
}

/// One proposed log entry. Every entry without terminal evidence is `Other`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum CapacityLog<'a> {
    PreparationFailed {
        stage: CapacityStage,
        failure: CapacityFailure<'a>,
    },
    CapacityExhausted {
        failure: CapacityFailure<'a>,
    },
    TurnInterrupted,
    FirstMessageChanged {
        state: FirstMessageDelivery,
    },
    Stopped {
        reason: &'a str,
    },
    Deleted,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum CapacityEvent<'a> {
    Absent,
    StatusChanged {
        agent: &'a str,
        from: AgentStatus,
        to: AgentStatus,
    },
    Deleted {
        agent: &'a str,
    },
    Other,
}

/// Status of the last skill installation that an Agent still records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacitySkill {
    Pending,
    Installed,
    Failed,
}

/// The stored Agent's preparation evidence before this publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CapacityPreparation<'a> {
    /// The Agent was reserved by a lifecycle request.
    pub lifecycle_origin: bool,
    pub warm_conversation: bool,
    pub live_skills: usize,
    pub conversation: bool,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
    pub operation: bool,
    pub queued_messages: usize,
    pub ready: bool,
    /// Supervisor key derived from the stored operation lease.
    pub open_operation: Option<&'a str>,
    pub debts: &'a [CapacityDebt<'a>],
    pub opened: bool,
    pub resolved_skills: Option<usize>,
}

/// One proposed publication beside the stored Agent it was planned from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CapacityPublication<'a> {
    pub status: AgentStatus,
    pub attempts: u32,
    pub lease: Option<&'a ActiveOpLease>,
    pub requested_stop: Option<&'a str>,
    pub receipts: &'a [CapacityReceipt<'a>],
    pub preparation: CapacityPreparation<'a>,
    pub agent: &'a str,
    pub next_status: AgentStatus,
    pub next_attempts: u32,
    pub next_lease: Option<&'a ActiveOpLease>,
    pub next_requested_stop: Option<&'a str>,
    pub next_receipts: &'a [CapacityReceipt<'a>],
    pub next_failure: Option<CapacityFailure<'a>>,
    pub next_debts: usize,
    pub next_cleanup_deferred: bool,
    pub next_last_skill: Option<CapacitySkill>,
    pub next_work_leased: bool,
    pub updated_at: &'a str,
    pub stop_reason: Option<&'a str>,
    pub stopped_at: Option<&'a str>,
    pub deleted_at: Option<&'a str>,
    pub holder: &'a str,
    pub fence: u64,
    pub appended_at: &'a str,
    pub logs: &'a [CapacityLog<'a>],
    pub event: CapacityEvent<'a>,
}

// Rule — Two Agent status observations agree only on the same status.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures capacity_same_status_rule(left, right, same)))]
pub fn same_status(left: AgentStatus, right: AgentStatus) -> bool {
    use AgentStatus::*;
    matches!(
        (left, right),
        (Starting, Starting)
            | (Ready, Ready)
            | (Working, Working)
            | (WaitingApproval, WaitingApproval)
            | (Paused, Paused)
            | (Stopping, Stopping)
            | (Stopped, Stopped)
            | (Restarting, Restarting)
            | (Deleting, Deleting)
            | (Failed, Failed)
            | (Deleted, Deleted)
    )
}

// Rule — Two receipts or debts name the same durable effect only for the same variant.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures capacity_same_effect_rule(left, right, same)))]
pub fn same_effect(left: CapacityEffect, right: CapacityEffect) -> bool {
    use CapacityEffect::*;
    matches!(
        (left, right),
        (AddWorktree, AddWorktree)
            | (MaterializeHome, MaterializeHome)
            | (OpenConversation, OpenConversation)
            | (CloseProcess, CloseProcess)
            | (RemoveHome, RemoveHome)
            | (RemoveWorktree, RemoveWorktree)
    )
}

// Rule — An optional event must report this Agent leaving its stored status for the terminal status.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures capacity_transition_event_rule(p, terminal, valid)))]
pub fn transition_event(p: &CapacityPublication<'_>, terminal: AgentStatus) -> bool {
    match p.event {
        CapacityEvent::Absent => true,
        CapacityEvent::StatusChanged { agent, from, to } => {
            agent == p.agent && same_status(from, p.status) && same_status(to, terminal)
        }
        _ => false,
    }
}

// Rule — The publication runs under the fence of the stored operation of this kind.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures capacity_operation_fence_rule(p, stop, held)))]
pub fn holds_operation(p: &CapacityPublication<'_>, stop: bool) -> bool {
    match p.lease {
        Some(lease) => {
            let held = lease.observe();
            let kind = if stop {
                matches!(held.kind, MajorOpKind::StopAgent)
            } else {
                matches!(held.kind, MajorOpKind::DeleteAgent)
            };
            kind && held.fence == p.fence
        }
        None => false,
    }
}

// Rule — A completed Stop reports one matching reason, time and transition under its own fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures capacity_stop_evidence_rule(p, valid)))]
pub fn stop_evidence(p: &CapacityPublication<'_>) -> bool {
    let Some(reason) = p.stop_reason else {
        return false;
    };
    let count = p.logs.len();
    let batch = match count {
        1 => true,
        2 => matches!(p.logs[0], CapacityLog::TurnInterrupted),
        3 => {
            matches!(p.logs[0], CapacityLog::TurnInterrupted)
                && matches!(
                    p.logs[1],
                    CapacityLog::FirstMessageChanged {
                        state: FirstMessageDelivery::Failed
                    }
                )
        }
        _ => false,
    };
    batch
        && matches!(p.logs[count - 1], CapacityLog::Stopped { reason: logged } if logged == reason)
        && matches!(p.status, AgentStatus::Stopping)
        && holds_operation(p, true)
        && matches!(p.next_status, AgentStatus::Stopped)
        && p.stopped_at == Some(p.appended_at)
        && p.updated_at == p.appended_at
        && p.next_requested_stop.is_none()
        && transition_event(p, AgentStatus::Stopped)
}

// Rule — A completed Delete appends exactly its marker at the deletion time under its own fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures capacity_delete_evidence_rule(p, valid)))]
pub fn delete_evidence(p: &CapacityPublication<'_>) -> bool {
    let event = match p.event {
        CapacityEvent::Absent => true,
        CapacityEvent::Deleted { agent } => agent == p.agent,
        _ => false,
    };
    event
        && p.logs.len() == 1
        && matches!(p.logs[0], CapacityLog::Deleted)
        && matches!(p.status, AgentStatus::Deleting)
        && holds_operation(p, false)
        && matches!(p.next_status, AgentStatus::Deleted)
        && p.deleted_at == Some(p.appended_at)
        && p.updated_at == p.appended_at
}

// Rule — An executing StartAgent has an Open intent only with its own debt and a complete request digest.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures capacity_open_intent_rule(p, open)))]
pub fn open_intent(p: &CapacityPublication<'_>) -> bool {
    let (Some(lease), Some(operation)) = (p.lease, p.preparation.open_operation) else {
        return false;
    };
    let held = lease.observe();
    if !matches!(held.kind, MajorOpKind::StartAgent)
        || !matches!(held.phase, OpExecPhase::Executing)
    {
        return false;
    }
    let debts = p.preparation.debts;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= debts.len(), debts == p.preparation.debts, p.lease == Some(lease),
            p.preparation.open_operation == Some(operation),
            lease_facts(lease).1 is StartAgent, lease_facts(lease).7 is Executing,
            forall |i: int| 0 <= i < index ==> !capacity_open_debt(#[trigger] debts@[i], operation@),
        decreases debts.len() - index
    ))]
    while index < debts.len() {
        let debt = debts[index];
        if matches!(debt.effect, CapacityEffect::OpenConversation)
            && debt.operation == operation
            && lower_hex_64(debt.request)
        {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Find whether any stored receipt already names this effect.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures capacity_effect_recorded_rule(receipts, effect, found)))]
pub fn effect_recorded(receipts: &[CapacityReceipt<'_>], effect: CapacityEffect) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= receipts.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] receipts@[i]).effect != effect,
        decreases receipts.len() - index
    ))]
    while index < receipts.len() {
        if same_effect(receipts[index].effect, effect) {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A lifecycle reservation without any recorded or observed runtime effect has nothing to remove.
#[cfg_attr(verus_keep_ghost, verus_spec(untouched => ensures capacity_untouched_rule(p, untouched)))]
pub fn preparation_untouched(p: &CapacityPublication<'_>) -> bool {
    let stored = &p.preparation;
    stored.lifecycle_origin
        && p.receipts.len() == 0
        && stored.debts.len() == 0
        && stored.resolved_skills.is_none()
        && !stored.warm_conversation
        && stored.live_skills == 0
        && !stored.conversation
        && stored.runtime_generation.is_none()
        && stored.active_turn.is_none()
        && !stored.operation
        && stored.queued_messages == 0
        && !stored.ready
}

// Rule — A startup failure may name only the step that the stored preparation evidence reached.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures capacity_preparation_stage_rule(p, stage, valid)))]
pub fn preparation_stage(p: &CapacityPublication<'_>, stage: CapacityStage) -> bool {
    if !matches!(p.status, AgentStatus::Starting) {
        return false;
    }
    let intent = open_intent(p);
    let before_open = !p.preparation.opened && !intent;
    match stage {
        CapacityStage::WaitForWorkspace => preparation_untouched(p),
        CapacityStage::OpenConversation => intent,
        CapacityStage::PublishReady => p.preparation.opened,
        CapacityStage::InstallSkill => {
            before_open && matches!(p.preparation.resolved_skills, Some(count) if count > 0)
        }
        CapacityStage::AddWorktree => {
            before_open && !effect_recorded(p.receipts, CapacityEffect::AddWorktree)
        }
        CapacityStage::MaterializeHome => {
            before_open && !effect_recorded(p.receipts, CapacityEffect::MaterializeHome)
        }
    }
}

// Rule — Read the single failure that this operation may report for the stored Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(logged => ensures capacity_logged_failure_rule(p, operation, logged)))]
pub fn logged_failure<'a>(
    p: &CapacityPublication<'a>,
    operation: Option<MajorOpKind>,
) -> Option<CapacityFailure<'a>> {
    if p.logs.len() != 1 {
        return None;
    }
    match (operation, p.logs[0]) {
        (Some(MajorOpKind::StartAgent), CapacityLog::PreparationFailed { stage, failure }) => {
            if preparation_stage(p, stage) {
                Some(failure)
            } else {
                None
            }
        }
        (Some(MajorOpKind::Turn), CapacityLog::CapacityExhausted { failure }) => Some(failure),
        _ => None,
    }
}

// Rule — The Agent keeps exactly the failure that its log reports.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures capacity_failure_retained_rule(p, operation, same)))]
pub fn failure_retained(p: &CapacityPublication<'_>, operation: Option<MajorOpKind>) -> bool {
    match (logged_failure(p, operation), p.next_failure) {
        (Some(logged), Some(retained)) => {
            logged.class == retained.class && logged.detail == retained.detail
        }
        _ => false,
    }
}

// Rule — A failed startup keeps the reported failure of its own StartAgent step.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures capacity_startup_failure_rule(p, valid)))]
pub fn startup_failure_evidence(p: &CapacityPublication<'_>) -> bool {
    let kind = match p.lease {
        Some(lease) => Some(lease.observe().kind),
        None => None,
    };
    matches!(p.status, AgentStatus::Starting)
        && matches!(p.next_status, AgentStatus::Failed)
        && p.updated_at == p.appended_at
        && failure_retained(p, kind)
        && transition_event(p, AgentStatus::Failed)
}

// Rule — Work is settled only without an operation, cleanup debt, deferred cleanup or pending skill.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures capacity_settled_rule(p, settled)))]
pub fn work_settled(p: &CapacityPublication<'_>) -> bool {
    p.next_lease.is_none()
        && p.next_debts == 0
        && !p.next_cleanup_deferred
        && !matches!(p.next_last_skill, Some(CapacitySkill::Pending))
}

// Rule — A live Agent without a Stop request may end on the exact capacity failure after all work settled.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures capacity_exhaustion_rule(p, operation, class, valid)))]
pub fn capacity_failure_evidence(
    p: &CapacityPublication<'_>,
    operation: Option<MajorOpKind>,
    class: &str,
) -> bool {
    p.status.is_live()
        && p.requested_stop.is_none()
        && matches!(p.next_status, AgentStatus::Failed)
        && work_settled(p)
        && !p.next_work_leased
        && p.updated_at == p.appended_at
        && failure_retained(p, operation)
        && matches!(p.next_failure, Some(failure) if failure.class == class)
        && transition_event(p, AgentStatus::Failed)
}

// Rule — Compare the stored numbered operation before and after the step, including both expiries.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures capacity_custody_unchanged_rule(p, held)))]
pub fn custody_unchanged(p: &CapacityPublication<'_>) -> bool {
    match (p.lease, p.next_lease) {
        (Some(current), Some(next)) => {
            let held = current.observe();
            next.renews(current)
                && current.renews(next)
                && held.fence == p.fence
                && held.owner == p.holder
        }
        _ => false,
    }
}

// Rule — Return the one receipt added after every stored receipt, with none changed or reordered.
#[cfg_attr(verus_keep_ghost, verus_spec(added => ensures capacity_added_receipt_rule(before, after, added)))]
pub fn added_receipt<'a>(
    before: &[CapacityReceipt<'a>],
    after: &[CapacityReceipt<'a>],
) -> Option<CapacityReceipt<'a>> {
    if after.len() == 0 || after.len() - 1 != before.len() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= before.len(), after.len() == before.len() + 1,
            forall |i: int| 0 <= i < index ==> capacity_same_receipt(#[trigger] before@[i], after@[i]),
        decreases before.len() - index
    ))]
    while index < before.len() {
        let old = before[index];
        let new = after[index];
        if !same_effect(old.effect, new.effect)
            || old.operation != new.operation
            || old.request != new.request
            || old.completed_at != new.completed_at
        {
            return None;
        }
        index += 1;
    }
    Some(after[before.len()])
}

// Rule — One new cleanup receipt under unchanged custody may use its operation's reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(reserve => ensures capacity_cleanup_step_rule(p, reserve)))]
pub fn cleanup_step(p: &CapacityPublication<'_>) -> Option<AppendCapacity> {
    if p.updated_at != p.appended_at
        || p.next_requested_stop != p.requested_stop
        || !custody_unchanged(p)
        || p.logs.len() != 0
    {
        return None;
    }
    let receipt = added_receipt(p.receipts, p.next_receipts)?;
    if receipt.completed_at != p.appended_at || effect_recorded(p.receipts, receipt.effect) {
        return None;
    }
    if matches!(p.status, AgentStatus::Stopping)
        && matches!(p.next_status, AgentStatus::Stopping)
        && holds_operation(p, true)
        && matches!(receipt.effect, CapacityEffect::CloseProcess)
        && p.requested_stop.is_some()
    {
        Some(AppendCapacity::StopOrFailure)
    } else if matches!(p.status, AgentStatus::Deleting)
        && matches!(p.next_status, AgentStatus::Deleting)
        && holds_operation(p, false)
        && matches!(
            receipt.effect,
            CapacityEffect::CloseProcess
                | CapacityEffect::RemoveHome
                | CapacityEffect::RemoveWorktree
        )
    {
        Some(AppendCapacity::Delete)
    } else {
        None
    }
}

// Rule — An empty retry keeps status and lifecycle custody, counts one attempt and adds no entry.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures capacity_empty_retry_rule(p, retry)))]
pub fn empty_retry(p: &CapacityPublication<'_>) -> bool {
    let (Some(current), Some(next)) = (p.lease, p.next_lease) else {
        return false;
    };
    matches!(
        current.observe().kind,
        MajorOpKind::StartAgent | MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
    ) && next.renews(current)
        && current.renews(next)
        && same_status(p.next_status, p.status)
        && p.next_attempts == p.attempts.saturating_add(1)
        && p.logs.len() == 0
}

// Rule — Select a reserve only for its own terminal evidence, cleanup step or empty retry.
#[cfg_attr(verus_keep_ghost, verus_spec(reserve => ensures capacity_publication_rule(p, class, reserve)))]
pub fn publication_reserve(p: &CapacityPublication<'_>, class: &str) -> AppendCapacity {
    if empty_retry(p) {
        return if matches!(p.status, AgentStatus::Stopping) {
            AppendCapacity::StopOrFailure
        } else {
            AppendCapacity::Delete
        };
    }
    let step = cleanup_step(p);
    if delete_evidence(p) || matches!(step, Some(AppendCapacity::Delete)) {
        return AppendCapacity::Delete;
    }
    let kind = match p.lease {
        Some(lease) => Some(lease.observe().kind),
        None => None,
    };
    if stop_evidence(p)
        || startup_failure_evidence(p)
        || capacity_failure_evidence(p, kind, class)
        || matches!(step, Some(AppendCapacity::StopOrFailure))
    {
        AppendCapacity::StopOrFailure
    } else {
        AppendCapacity::Normal
    }
}

// Rule — A requested Stop may cross into the Delete reserve only under its own fence and evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures capacity_stop_overflow_rule(p, allowed)))]
pub fn stop_may_use_delete(p: &CapacityPublication<'_>) -> bool {
    matches!(p.status, AgentStatus::Stopping)
        && p.requested_stop.is_some()
        && holds_operation(p, true)
        && (empty_retry(p)
            || stop_evidence(p)
            || matches!(cleanup_step(p), Some(AppendCapacity::StopOrFailure)))
}
