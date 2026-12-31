//! Preserve active-turn admission and the order of withheld dispatches.

use cma_conversation_types::sandbox::{agent_io::AgentInputOrder, AgentApprovalDecision};
use cma_sandbox_domain::agent_operation::admission::valid_operation_approval_id;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::{agent_operation_error::AgentOperationError, capabilities::RuntimeCapability};
pub use cma_sandbox_domain::{agent_skill_status::AgentSkillInstallStatus, status::AgentStatus};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Read back the exact Agent returned by the store, or report that the requested record is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_agent_read_rule(observed, result)))]
pub fn operation_agent_read<A>(observed: Option<A>) -> Result<A, ()> {
    match observed {
        Some(agent) => Ok(agent),
        None => Err(()),
    }
}

// Rule — A readiness reply is current only while positive time remains on its original deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_readiness_current_rule(remaining, result)))]
pub fn trigger_readiness_current(remaining: Option<u128>) -> bool {
    match remaining {
        Some(nanos) => nanos > 0,
        None => false,
    }
}

// Rule — Only a Ready Agent with no dispatch receipt may proceed to the live Trigger binding check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_ready_without_dispatch_rule(status, dispatch, result)))]
pub fn trigger_ready_without_dispatch<D>(status: AgentStatus, dispatch: Option<D>) -> bool {
    dispatch.is_none() && matches!(status, AgentStatus::Ready)
}

// Rule — Preserve a dispatched receipt. A control or linear input cannot return a queued result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_dispatch_result_rule(receipt, result)))]
pub fn control_dispatch_result<R>(receipt: Option<R>) -> Result<R, &'static str> {
    match receipt {
        Some(receipt) => Ok(receipt),
        None => Err("a control or linear input was incorrectly queued"),
    }
}

// Rule — Preserve the active turn exactly when its recorded sequence is positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures positive_active_turn_rule(turn, result)))]
pub fn positive_active_turn(turn: Option<u64>) -> Option<u64> {
    match turn {
        Some(sequence) if sequence > 0 => Some(sequence),
        _ => None,
    }
}

// Rule — A Ready Agent may start a new turn only when there is no active turn on its record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures no_recorded_turn_rule(turn, result)))]
pub fn no_recorded_turn(turn: Option<u64>) -> bool {
    turn.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentRefusal {
    Missing,
    StaleGeneration,
    Unavailable,
}

// Rule — Only an admitted command can recover a missing or superseded runtime attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recover_runtime_attachment_rule(claim, refusal, result)))]
pub fn recover_runtime_attachment<C>(claim: Option<C>, refusal: AttachmentRefusal) -> bool {
    claim.is_some() && matches!(refusal, AttachmentRefusal::Missing | AttachmentRefusal::StaleGeneration)
}

// Rule — Text contains content exactly when it has a non-whitespace Unicode scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_text_content_rule(text, result)))]
pub fn agent_text_content(text: &str) -> bool {
    text.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !character.is_whitespace()))]
        |character: char| !character.is_whitespace(),
    )
}

// Rule — A message must contain content within the configured UTF-8 byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_message_valid_rule(text, limit, result)))]
pub fn agent_message_valid(text: &str, limit: usize) -> bool {
    text.as_bytes().len() <= limit && agent_text_content(text)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingRuntime {
    Conversation,
    Generation,
}

// Rule — An unconfigured conversation refuses before a missing generation, and the current target is retained verbatim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_coordinates_rule(conversation, generation, result)))]
pub fn runtime_coordinates(
    conversation: Option<&str>,
    generation: Option<u64>,
) -> Result<(&str, u64), MissingRuntime> {
    let Some(conversation) = conversation else {
        return Err(MissingRuntime::Conversation);
    };
    if !agent_text_content(conversation) {
        return Err(MissingRuntime::Conversation);
    }
    match generation {
        Some(generation) if generation > 0 => Ok((conversation, generation)),
        _ => Err(MissingRuntime::Generation),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageStatus {
    Ready,
    Paused,
}

// Rule — Only a Ready or Paused Agent can start ordinary message admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_status_rule(status, result)))]
pub fn message_status(status: AgentStatus) -> Option<MessageStatus> {
    match status {
        AgentStatus::Ready => Some(MessageStatus::Ready),
        AgentStatus::Paused => Some(MessageStatus::Paused),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageDispatch {
    Direct,
    Queue,
    FundingCheckpoint,
    QueueMetadata,
}

// Rule — A waiting parent or Paused Agent queues, with a funding refusal before any unpersistable metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_dispatch_rule(status, parent_queues, funded, metadata_entries, task_acceptance, result)))]
pub fn message_dispatch(
    status: MessageStatus,
    parent_queues: bool,
    funded: bool,
    metadata_entries: usize,
    task_acceptance: bool,
) -> MessageDispatch {
    if !parent_queues && matches!(status, MessageStatus::Ready) {
        return MessageDispatch::Direct;
    }
    if funded {
        return MessageDispatch::FundingCheckpoint;
    }
    if metadata_entries > 0 || task_acceptance {
        return MessageDispatch::QueueMetadata;
    }
    MessageDispatch::Queue
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueAdmission {
    RefuseClaim,
    Full(usize),
    Admit,
}

// Rule — A retained claim cannot queue a message. Otherwise queue only below the exact capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_admission_rule(claim, count, maximum, result)))]
pub fn queue_admission<C>(claim: Option<&C>, count: usize, maximum: usize) -> QueueAdmission {
    if claim.is_some() {
        QueueAdmission::RefuseClaim
    } else if count >= maximum {
        QueueAdmission::Full(maximum)
    } else {
        QueueAdmission::Admit
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CommandEvidence {
    ExternalEvent,
    TaskAcceptance,
}

// Rule — Supplied event evidence requires command authority. Supplied task acceptance requires its durable claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_evidence_rule(kind, evidence, authority, result)))]
pub fn command_evidence<E, A>(
    kind: CommandEvidence,
    evidence: Option<&E>,
    authority: Option<&A>,
) -> Result<(), &'static str> {
    if evidence.is_none() || authority.is_some() {
        return Ok(());
    }
    Err(match kind {
        CommandEvidence::ExternalEvent => "external events require durable command execution",
        CommandEvidence::TaskAcceptance => "task acceptance requires durable admission",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MessageRoute {
    Submit,
    Linear(Option<u64>),
    Refuse(&'static str),
}

// Rule — Admit ordinary submission and explicit linear order, retaining the exact optional predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_route_rule(order, result)))]
pub fn message_route(order: AgentInputOrder) -> MessageRoute {
    match order {
        AgentInputOrder::Append | AgentInputOrder::InterruptAfterTurn { .. } => MessageRoute::Submit,
        AgentInputOrder::AfterTurn { turn_sequence } => MessageRoute::Linear(turn_sequence),
        AgentInputOrder::AfterLatestTurn { .. } => {
            MessageRoute::Refuse("conditional input requires durable admission")
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveTurn {
    RefuseStatus,
    NoTurn,
    Current(u64),
}

// Rule — The current status must be allowed before a positive active turn can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_turn_rule(status, allowed, turn, result)))]
pub fn active_turn(status: AgentStatus, allowed: &[AgentStatus], turn: Option<u64>) -> ActiveTurn {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= allowed.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] allowed@[i] != status,
        decreases allowed.len() - index,
    ))]
    while index < allowed.len() {
        use AgentStatus::*;
        let same_status = match status {
            Starting => matches!(allowed[index], Starting),
            Ready => matches!(allowed[index], Ready),
            Working => matches!(allowed[index], Working),
            WaitingApproval => matches!(allowed[index], WaitingApproval),
            Paused => matches!(allowed[index], Paused),
            Stopping => matches!(allowed[index], Stopping),
            Stopped => matches!(allowed[index], Stopped),
            Restarting => matches!(allowed[index], Restarting),
            Deleting => matches!(allowed[index], Deleting),
            Failed => matches!(allowed[index], Failed),
            Deleted => matches!(allowed[index], Deleted),
        };
        if same_status {
            return match turn {
                Some(turn) if turn > 0 => ActiveTurn::Current(turn),
                _ => ActiveTurn::NoTurn,
            };
        }
        index += 1;
    }
    ActiveTurn::RefuseStatus
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FirstMessageBoundary {
    Terminal,
    Dispatch,
}

// Rule — Return the exact reservation that still blocks the requested boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_reservation_rule(boundary, delivery, result)))]
pub fn first_message_reservation(
    boundary: FirstMessageBoundary,
    delivery: Option<FirstMessageDelivery>,
) -> Option<FirstMessageDelivery> {
    use FirstMessageDelivery::*;

    match (boundary, delivery) {
        (_, Some(Queued | DispatchFenced | RecoveryRequired)) => delivery,
        (FirstMessageBoundary::Terminal, Some(WriteConfirmed | ExecutionObserved)) => delivery,
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchGate {
    SkillPending,
    InProgress(u64),
    RecoveryRequired(u64),
    Available,
}

// Rule — Any pending skill blocks dispatch first. Otherwise retain the exact unfinished operation and its refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_available_rule(skills, operation, result)))]
pub fn operation_available(skills: &[AgentSkillInstallStatus], operation: Option<(u64, AgentOperationDelivery)>) -> DispatchGate {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= skills.len(),
            forall|i: int| 0 <= i < index ==> !(#[trigger] skills@[i] is Pending),
        decreases skills.len() - index,
    ))]
    while index < skills.len() {
        if matches!(skills[index], AgentSkillInstallStatus::Pending) {
            return DispatchGate::SkillPending;
        }
        index += 1;
    }
    match operation {
        Some((sequence, AgentOperationDelivery::DispatchFenced)) => DispatchGate::InProgress(sequence),
        Some((sequence, AgentOperationDelivery::RecoveryRequired)) => DispatchGate::RecoveryRequired(sequence),
        _ => DispatchGate::Available,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferenceTitle {
    Keep,
    StatusConflict,
    Overflow,
    Write(u64),
}

// Rule — Every supplied preference revision must identify the current committed preferences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preferences_revision_rule(current, authorized, requested, result)))]
pub fn preferences_revision(current: u64, authorized: Option<u64>, requested: Option<u64>) -> bool {
    match (authorized, requested) {
        (None, None) => true,
        (Some(expected), None) | (None, Some(expected)) => expected == current,
        (Some(authorized), Some(requested)) => authorized == current && requested == current,
    }
}

// Rule — Keep an unchanged title even without a live runtime. A changed title needs a live Agent, a generation and the next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preference_title_rule(current, requested, status, generation, revision, result)))]
pub fn preference_title(
    current: Option<&str>,
    requested: &str,
    status: AgentStatus,
    generation: Option<u64>,
    revision: u64,
) -> PreferenceTitle {
    if let Some(title) = current {
        if title == requested {
            return PreferenceTitle::Keep;
        }
    }
    if !status.is_live() || generation.is_none() {
        return PreferenceTitle::StatusConflict;
    }
    match revision.checked_add(1) {
        Some(next) => PreferenceTitle::Write(next),
        None => PreferenceTitle::Overflow,
    }
}

// Rule — Interrupt resumes Working only when the original status was WaitingApproval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_status_rule(status, result)))]
pub fn interrupt_status(status: AgentStatus) -> Option<AgentStatus> {
    if matches!(status, AgentStatus::WaitingApproval) {
        Some(AgentStatus::Working)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ApprovalEntry<'a> {
    pub id: &'a str,
    pub action: Option<&'a str>,
    pub detail: Option<&'a str>,
    pub locator: Option<&'a str>,
}

// Rule — Select the first Store entry for the exact request. Leaving
// WaitingApproval depends on the length of the complete Store result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_approval_rule(requested, entries, result)))]
pub fn pending_approval<'a>(
    requested: &str,
    entries: &[Option<ApprovalEntry<'a>>],
) -> Option<(ApprovalEntry<'a>, bool)> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= entries.len(),
            forall|i: int| 0 <= i < index ==> !approval_entry_matches(requested, #[trigger] entries@[i]),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        if let Some(entry) = entries[index] {
            if entry.id == requested {
                return Some((entry, entries.len() > 1));
            }
        }
        index += 1;
    }
    None
}

// Rule — Only an Abort can proceed without the model credit admission check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_requires_credit_rule(decision, result)))]
pub fn approval_requires_credit(decision: AgentApprovalDecision) -> bool {
    !matches!(decision, AgentApprovalDecision::Abort)
}

// Rule — An approval command carries the matching runtime decision without substituting a different response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_runtime_value_rule(decision, allow, deny, abort, result)))]
pub fn approval_runtime_value<D>(
    decision: AgentApprovalDecision,
    allow: D,
    deny: D,
    abort: D,
) -> D {
    match decision {
        AgentApprovalDecision::Allow => allow,
        AgentApprovalDecision::Deny => deny,
        AgentApprovalDecision::Abort => abort,
    }
}

// Rule — A task or Trigger effect carries the exact captured claim.
// With no effect there is nothing to bind, and a missing claim refuses an effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_message_effect_rule(effect, claim, result)))]
pub fn claimed_message_effect<'a, 'b, E, C>(
    effect: Option<&'a E>,
    claim: Option<&'b C>,
) -> Result<Option<(&'a E, &'b C)>, ()> {
    match (effect, claim) {
        (None, _) => Ok(None),
        (Some(effect), Some(claim)) => Ok(Some((effect, claim))),
        (Some(_), None) => Err(()),
    }
}

// Rule — Keep the affirmative capability result or refuse with the exact original missing ability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capability_operation_result_rule(observed, result)))]
pub fn capability_operation_result(
    observed: Result<(), RuntimeCapability>,
) -> Result<(), AgentOperationError> {
    match observed {
        Ok(()) => Ok(()),
        Err(capability) => Err(AgentOperationError::CapabilityUnsupported { capability }),
    }
}

// Rule — Reject an invalid approval identifier with its existing public error text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_id_operation_result_rule(approval_id, &result)))]
pub fn approval_id_operation_result(approval_id: &str) -> Result<(), AgentOperationError> {
    if valid_operation_approval_id(approval_id) {
        Ok(())
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_strlit("invalid agent.operation.intent"); }
        Err(AgentOperationError::InvalidRequest("invalid agent.operation.intent".to_owned()))
    }
}
