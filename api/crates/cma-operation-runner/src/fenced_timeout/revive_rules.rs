//! Select the retained lifecycle transitions that require current write custody.

use super::{
    pause_rules::pause_publication_needs_current_custody, projected_provider_object, Confirmed,
    OperationContext, OperationResource, QuiescenceTarget, RollbackCause,
};
use crate::receiver::provider_object_frame_matches;
pub use cma_sandbox_domain::home_recovery::retained_home_resume_permit_matches;
pub use cma_sandbox_domain::home_restore_custody::revive_restore_pin;
use cma_sandbox_contract::runtime::{RuntimeLifecycle, RuntimeTransitionAction};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_types::content_digest::order::sort_entries;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_rules_spec.rs");

/// Rule — Select each Ready Agent for notification in its original publication order.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures revive_ready_notification_rule(roster@, selected@)
))]
pub fn revive_ready_notification_indices(roster: &[AgentStatus]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= roster@.len(),
        selected@ == revive_ready_notification_prefix(roster@, index as int),
        decreases roster@.len() - index,
    ))]
    while index < roster.len() {
        if matches!(roster[index], AgentStatus::Ready) {
            selected.push(index);
        }
        index += 1;
    }
    selected
}

/// Rule — A reopened conversation advances past its retained generation and reaches the admitted runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_attachment_generation_rule(previous, runtime, result)
))]
pub fn revive_attachment_generation(previous: Option<u64>, runtime: u64) -> Option<u64> {
    let next = match previous {
        Some(previous) if previous > 0 && previous < u64::MAX => previous + 1,
        _ => return None,
    };
    Some(if next >= runtime { next } else { runtime })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveAgentPublicationState {
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub has_turn_timeout: bool,
    pub generation: Option<u64>,
    pub revision: u64,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveAgentPublication<Opened, Fault> {
    Conflict,
    Opened { receipt: Opened, generation: u64, sequence: Option<u64> },
    Fault { receipt: Fault, revision: u64, sequence: Option<u64> },
}

/// Rule — Publish each eligible parked Agent's exact receipt and log position, with the original admission and overflow refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures revive_agent_publication_rule(agent, runtime_generation, outcome, plan),
))]
pub fn revive_agent_publication<Opened, Fault>(
    agent: ReviveAgentPublicationState,
    runtime_generation: u64,
    outcome: Result<Opened, Fault>,
) -> ReviveAgentPublication<Opened, Fault> {
    if !matches!(agent.status, AgentStatus::Paused)
        || agent.active_turn.is_some()
        || agent.has_turn_timeout
    {
        return ReviveAgentPublication::Conflict;
    }
    let Some(generation) = revive_attachment_generation(agent.generation, runtime_generation) else {
        return ReviveAgentPublication::Conflict;
    };
    match outcome {
        Ok(receipt) => ReviveAgentPublication::Opened {
            receipt,
            generation,
            sequence: agent.sequence.checked_add(2),
        },
        Err(receipt) => {
            let Some(revision) = agent.revision.checked_add(1) else {
                return ReviveAgentPublication::Conflict;
            };
            ReviveAgentPublication::Fault {
                receipt,
                revision,
                sequence: agent.sequence.checked_add(1),
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveAttachment<'a> {
    pub slot: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub fence: u64,
    pub operation: &'a str,
    pub conversation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveAttachmentTarget<'a> {
    pub status: AgentStatus,
    pub agent_parent: (&'a str, &'a str),
    pub sandbox_parent: (&'a str, &'a str),
    pub agent: &'a str,
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub expected_generation: u64,
}

/// Rule — Only the exact Ready Agent and its reopened conversation may take this attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_attachment_identity_rule(target, observed, accepted)
))]
pub fn revive_attachment_matches(
    target: ReviveAttachmentTarget<'_>,
    observed: ReviveAttachment<'_>,
) -> bool {
    matches!(target.status, AgentStatus::Ready)
        && target.agent_parent.0 == target.sandbox_parent.0
        && target.agent_parent.1 == target.sandbox_parent.1
        && observed.slot == target.agent
        && observed.runtime == target.runtime
        && matches!(target.boot, Some(boot) if boot == observed.boot)
        && observed.fence > 0
        && !observed.operation.is_empty()
        && matches!(target.conversation, Some(id) if id == observed.conversation)
        && matches!(target.generation, Some(value) if value == target.expected_generation)
}

/// Rule — Use the first exact Agent in the publication roster.
#[cfg_attr(verus_keep_ghost, verus_spec(index =>
    ensures revive_roster_index_rule(roster@, requested, index)
))]
pub fn revive_roster_index(roster: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= roster@.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] roster@[i])@ != requested@,
        decreases roster@.len() - index,
    ))]
    while index < roster.len() {
        if roster[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveParticipant<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub revision: u64,
    pub conversation: Option<&'a str>,
    pub sequence: u64,
    pub generation: Option<u64>,
}

/// Rule — Admit only the exact paused Agent and original conversation, rejecting a repeated Agent in sorted batch order.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures retained_reopen_position_rule(parents, status, position, planned, previous, allowed),
))]
pub fn retained_reopen_position_matches(
    parents: (&str, &str),
    status: AgentStatus,
    position: ReviveParticipant<'_>,
    planned: (&str, &str),
    previous: Option<&str>,
) -> bool {
    parents.0 == parents.1
        && matches!(status, AgentStatus::Paused)
        && position.id == planned.0
        && !planned.1.is_empty()
        && matches!(position.conversation, Some(conversation) if conversation == planned.1)
        && !matches!(previous, Some(previous) if previous == position.id)
}

// Rule — Every retained participant must still occupy the exact admitted position in this Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_participant_matches_rule(sandbox, planned, current, accepted),
))]
pub fn revive_participant_matches(
    sandbox: &str,
    planned: ReviveParticipant<'_>,
    current: Option<(&str, ReviveParticipant<'_>)>,
) -> bool {
    let Some((parent, current)) = current else {
        return false;
    };
    parent == sandbox && same_revive_participant_position(planned, current)
}

/// Rule — Compare every recorded Agent position field using the original conversation cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_participant_position_rule(planned, current, accepted),
))]
pub fn same_revive_participant_position(
    planned: ReviveParticipant<'_>,
    current: ReviveParticipant<'_>,
) -> bool {
    current.id == planned.id
        && current.owner == planned.owner
        && current.workspace == planned.workspace
        && current.worktree == planned.worktree
        && current.revision == planned.revision
        && match (current.conversation, planned.conversation) {
            (Some(current), Some(planned)) => current == planned,
            _ => false,
        }
        && current.sequence == planned.sequence
        && current.generation == planned.generation
}

/// Rule — Select the first row with the admitted Agent ID only when its full position matches.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures revive_publication_agent_rule(planned, rows@, selected),
))]
pub fn select_revive_publication_agent<'a, A>(
    planned: ReviveParticipant<'_>,
    rows: &[(ReviveParticipant<'_>, &'a A)],
) -> Option<&'a A> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows@.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] rows@[i]).0.id@ != planned.id@,
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let (current, agent) = rows[index];
        if current.id == planned.id {
            return if same_revive_participant_position(planned, current) { Some(agent) } else { None };
        }
        index += 1;
    }
    None
}

// Rule — Qualify the full retained receipt roster against the paused Agent map and its exact cardinality.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_participant_roster_rule(sandbox, paused_count, positions@, accepted),
))]
pub fn revive_participant_roster_matches(
    sandbox: &str,
    paused_count: usize,
    positions: &[(ReviveParticipant<'_>, Option<(&str, ReviveParticipant<'_>)>)],
) -> bool {
    if paused_count != positions.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        paused_count == positions@.len(),
        index <= positions@.len(),
        forall|i: int| 0 <= i < index ==>
            revive_participant_relation(sandbox, (#[trigger] positions@[i]).0, positions@[i].1),
        decreases positions@.len() - index,
    ))]
    while index < positions.len() {
        let (planned, current) = positions[index];
        if !revive_participant_matches(sandbox, planned, current) {
            #[cfg(verus_keep_ghost)]
            proof! {
                let position = index as int;
                assert(!revive_participant_relation(sandbox, positions@[position].0, positions@[position].1));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Use the first receipt for this Agent and return only its reopened slot.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures revive_reopened_slot_rule(receipts@, requested, selected),
))]
pub fn revive_reopened_slot<'a, S>(
    receipts: &[(&str, Option<&'a S>)],
    requested: &str,
) -> Option<&'a S> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= receipts@.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] receipts@[i]).0@ != requested@,
        decreases receipts@.len() - index,
    ))]
    while index < receipts.len() {
        let (agent, slot) = receipts[index];
        if agent == requested {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(exists|matched: int| 0 <= matched < receipts@.len()
                    && (#[trigger] receipts@[matched]).0@ == requested@
                    && (forall|previous: int| 0 <= previous < matched
                        ==> (#[trigger] receipts@[previous]).0@ != requested@)
                    && slot == receipts@[matched].1) by {
                    let matched = index as int;
                    assert(receipts@[matched].0@ == requested@);
                }
            }
            return slot;
        }
        index += 1;
    }
    None
}

// Rule — Select the exact reopened receipt for every matching Agent in original Agent order.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures revive_reopened_roster_rule(agents@, receipts@, selected@),
))]
pub fn revive_reopened_roster<'a, S>(
    agents: &[&str],
    receipts: &[(&str, Option<&'a S>)],
) -> Vec<(usize, &'a S)> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents@.len(),
        revive_reopened_roster_prefix(agents@, receipts@, index as int, selected@),
        forall|i: int| 0 <= i < selected@.len() ==> (#[trigger] selected@[i]).0 < index,
        decreases agents@.len() - index,
    ))]
    while index < agents.len() {
        let slot = revive_reopened_slot(receipts, agents[index]);
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost prior = selected@; }
        if let Some(slot) = slot {
            selected.push((index, slot));
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            if slot is Some {
                assert(selected@.last().0 == index);
                assert(selected@.drop_last() == prior);
            }
            if prior.len() > 0 {
                assert(prior.last() == prior[prior.len() - 1]);
            }
            assert(revive_reopened_roster_prefix(
                agents@, receipts@, index as int + 1, selected@,
            ));
        }
        index += 1;
    }
    selected
}

/// Rule — A changed Agent has an attachment exactly when it is Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_attachment_presence_rule(status, present, accepted)
))]
pub fn revive_attachment_presence_matches(status: AgentStatus, present: bool) -> bool {
    matches!(status, AgentStatus::Ready) == present
}

// Rule — Only a running replacement boot at the original handle may proceed to
// status validation before an unlaunched Revive suspends its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_predecessor_inspection_result(handle, observed, lifecycle, original_boot, boot, result),
))]
pub fn revive_predecessor_inspection(
    handle: &str,
    observed: &str,
    lifecycle: &RuntimeLifecycle,
    original_boot: &str,
    boot: &str,
) -> bool {
    handle == observed && lifecycle.is_running() && boot != original_boot
}

// Rule — The exact admission must survive the second read before sampling
// live custody. A missing or changed admission cannot authorize suspension.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_predecessor_custody_one_answer(admission, reread, equal, current),
    ensures revive_predecessor_custody_result(admission, reread, equal, current, result),
))]
pub fn revive_predecessor_custody<'a, T, E: Fn(&'a T, &'a T) -> bool, C: Fn() -> bool>(
    admission: &'a T,
    reread: Option<&'a T>,
    equal: E,
    current: C,
) -> bool {
    match reread {
        Some(stored) => equal(admission, stored) && current(),
        None => false,
    }
}

/// The boot and readiness fields from one already identity-checked status reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveBoot<'a> {
    pub id: &'a str,
    pub installation_ready: bool,
    pub restore_pending: bool,
}

// Rule — Revive needs a ready successor boot distinct from the retained boot.
// If a receiver dispatch already exists, that exact boot must still be observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_boot_result(predecessor, dispatched, observed, result),
))]
pub fn revive_boot_allowed(
    predecessor: Option<&str>,
    dispatched: Option<&str>,
    observed: ReviveBoot<'_>,
) -> bool {
    if !observed.installation_ready || observed.restore_pending {
        return false;
    }
    if let Some(predecessor) = predecessor {
        if predecessor == observed.id {
            return false;
        }
    }
    match dispatched {
        Some(dispatched) => dispatched == observed.id,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveSuccessorRefusal<E> {
    Status(E),
    Boot,
}

// Rule — Keep the exact status refusal before checking the admitted successor boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_successor_result(status, predecessor, dispatched, observed, result),
))]
pub fn qualify_revive_successor<E>(
    status: Result<(), E>,
    predecessor: Option<&str>,
    dispatched: Option<&str>,
    observed: ReviveBoot<'_>,
) -> Result<(), ReviveSuccessorRefusal<E>> {
    if let Err(error) = status {
        return Err(ReviveSuccessorRefusal::Status(error));
    }
    if !revive_boot_allowed(predecessor, dispatched, observed) {
        return Err(ReviveSuccessorRefusal::Boot);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveReceiverIdentity<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedReopenAttempt {
    Revive,
    UpdateTarget,
    UpdateRollback(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedReopenClaim<'a> {
    pub lease: &'a ActiveOpLease,
    pub owner_epoch: u64,
    pub attempt: RetainedReopenAttempt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedReopenRefusal {
    StaleFence(u64),
    LostAuthority,
}

/// Rule — Report the current fence first, then require the original retained operation and runtime before verifying its receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_reopen_custody_rule(admitted, observed, now_ms, identity, result),
))]
pub fn retained_reopen_custody(
    admitted: RetainedReopenClaim<'_>,
    observed: RetainedReopenClaim<'_>,
    now_ms: i64,
    identity: ((u64, ReviveReceiverIdentity<'_>), Option<(u64, ReviveReceiverIdentity<'_>)>),
) -> Result<(), RetainedReopenRefusal> {
    let original = admitted.lease.observe();
    let current = observed.lease.observe();
    if current.fence != original.fence {
        return Err(RetainedReopenRefusal::StaleFence(current.fence));
    }
    let (same_attempt, deadline) = match (admitted.attempt, observed.attempt) {
        (RetainedReopenAttempt::Revive, RetainedReopenAttempt::Revive)
        | (RetainedReopenAttempt::UpdateTarget, RetainedReopenAttempt::UpdateTarget) => {
            (true, current.deadline_ms)
        }
        (RetainedReopenAttempt::UpdateRollback(old), RetainedReopenAttempt::UpdateRollback(new)) => {
            (old == new, old)
        }
        _ => (false, current.deadline_ms),
    };
    if current.id != original.id
        || current.kind as u8 != original.kind as u8
        || current.owner != original.owner
        || current.phase as u8 != original.phase as u8
        || current.deadline_ms != original.deadline_ms
        || observed.owner_epoch != admitted.owner_epoch
        || !same_attempt
        || now_ms >= current.until_ms
        || now_ms >= deadline
        || !match identity.1 {
            Some((fence, receiver)) => {
                fence == identity.0.0 && revive_payload_receiver_matches(identity.0.1, Some(receiver))
            }
            None => false,
        }
    {
        return Err(RetainedReopenRefusal::LostAuthority);
    }
    Ok(())
}

/// Rule — Revive sends only to the Sandbox, generation, Home and boot named by the batch provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures revive_payload_receiver_result(observed, planned, matches),
))]
pub fn revive_payload_receiver_matches(
    observed: ReviveReceiverIdentity<'_>,
    planned: Option<ReviveReceiverIdentity<'_>>,
) -> bool {
    let Some(planned) = planned else {
        return false;
    };
    observed.sandbox == planned.sandbox
        && observed.generation == planned.generation
        && observed.home == planned.home
        && observed.boot == planned.boot
}

// Rule — Only an unlaunched attempt with a fresh stopped predecessor may skip reading persisted dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_resume_dispatch_read_result(replay_permit, stopped_predecessor, result),
))]
pub fn revive_needs_dispatch_read(replay_permit: bool, stopped_predecessor: bool) -> bool {
    replay_permit || !stopped_predecessor
}

// Rule — Observe the stopped predecessor only when Resume has no saved permit.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures resume_needs_stopped_predecessor_rule(action, saved, read),
))]
pub fn resume_needs_stopped_predecessor<P>(
    action: RuntimeTransitionAction,
    saved: Option<&P>,
) -> bool {
    matches!(action, RuntimeTransitionAction::Resume) && saved.is_none()
}

/// The next read after observing whether this attempt already has a Resume permit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveResumeRead {
    StoppedPredecessor,
    Dispatch,
    SkipDispatch,
}

// Rule — A retained permit requires dispatch readback. A fresh attempt reads the stopped predecessor first and skips dispatch readback only after a confirmed stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_resume_read_result(replay_permit, stopped_predecessor, result),
))]
pub fn revive_resume_read(
    replay_permit: bool,
    stopped_predecessor: Option<bool>,
) -> ReviveResumeRead {
    match stopped_predecessor {
        None if !replay_permit => ReviveResumeRead::StoppedPredecessor,
        None => ReviveResumeRead::Dispatch,
        Some(stopped) if revive_needs_dispatch_read(replay_permit, stopped) => {
            ReviveResumeRead::Dispatch
        }
        Some(_) => ReviveResumeRead::SkipDispatch,
    }
}

/// The provider effect selected by the retained dispatch observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveResumeRoute<D> {
    Inspect(D),
    Resume,
}

// Rule — A present dispatch permits inspection of that exact dispatch. An absent dispatch permits Resume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_resume_route_result(dispatch, result)))]
pub fn revive_resume_route<D>(dispatch: Option<D>) -> ReviveResumeRoute<D> {
    match dispatch {
        Some(retained) => ReviveResumeRoute::Inspect(retained),
        None => ReviveResumeRoute::Resume,
    }
}

/// The runtime coordinates and running tag from one provider inspection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveInspection<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub running: bool,
}

// Rule — Replay inspects a running replacement at the exact retained and dispatched handle, Sandbox and generation before reading status.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_inspection_matches_result(retained, dispatched, sandbox, generation, inspected, accepted)))]
pub fn revive_inspection_matches(
    retained: &str,
    dispatched: &str,
    sandbox: &str,
    generation: u64,
    inspected: ReviveInspection<'_>,
) -> bool {
    inspected.handle == retained
        && inspected.handle == dispatched
        && inspected.sandbox == sandbox
        && inspected.generation == generation
        && inspected.running
}

/// The status source authorized by the retained provider inspection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveInspectionRoute<'a, S> {
    Unobserved,
    Refuse,
    UseObserved(&'a str, S),
    ReadStatus(&'a str),
}

// Rule — Distinguish an absent observation from unrelated compute. Use embedded status or read it only from the exact running runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_inspection_route_result(retained, dispatched, sandbox, generation, inspected, result),
))]
pub fn revive_inspection_route<'a, S>(
    retained: &str,
    dispatched: &str,
    sandbox: &str,
    generation: u64,
    inspected: Option<(ReviveInspection<'a>, Option<S>)>,
) -> ReviveInspectionRoute<'a, S> {
    let Some((inspected, status)) = inspected else {
        return ReviveInspectionRoute::Unobserved;
    };
    if !revive_inspection_matches(retained, dispatched, sandbox, generation, inspected) {
        return ReviveInspectionRoute::Refuse;
    }
    match status {
        Some(status) => ReviveInspectionRoute::UseObserved(inspected.handle, status),
        None => ReviveInspectionRoute::ReadStatus(inspected.handle),
    }
}

/// The original stop may be verified only after the retained Resume is fenced.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveResumeFence {
    VerifyOriginal,
    Yield,
}

// Rule — A confirmed Resume fence permits original-stop verification; a refused fence yields before any probe.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_resume_fence_result(fenced, result)))]
pub fn revive_resume_fence(fenced: bool) -> ReviveResumeFence {
    if fenced {
        ReviveResumeFence::VerifyOriginal
    } else {
        ReviveResumeFence::Yield
    }
}

/// The actual effect result that determines the next replacement rollback step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveReplacementObservation<P, E> {
    InitialStop(Result<(), E>),
    Reservation(Option<P>),
    Placement { permit: P, current: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveReplacementStep<P> {
    AlreadyStopped,
    ReserveSuspend,
    CheckPlacement(P),
    StopReplacement(P),
    Yield,
}

// Rule — Skip reservation for a stopped replacement. Otherwise require the exact reserved permit and current placement before sending its stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_replacement_step_result(observed, result)))]
pub fn revive_replacement_step<P, E>(
    observed: ReviveReplacementObservation<P, E>,
) -> ReviveReplacementStep<P> {
    match observed {
        ReviveReplacementObservation::InitialStop(Ok(())) => ReviveReplacementStep::AlreadyStopped,
        ReviveReplacementObservation::InitialStop(Err(_)) => ReviveReplacementStep::ReserveSuspend,
        ReviveReplacementObservation::Reservation(Some(permit)) => {
            ReviveReplacementStep::CheckPlacement(permit)
        }
        ReviveReplacementObservation::Placement { permit, current: true } => {
            ReviveReplacementStep::StopReplacement(permit)
        }
        ReviveReplacementObservation::Reservation(None)
        | ReviveReplacementObservation::Placement { current: false, .. } => ReviveReplacementStep::Yield,
    }
}

/// The next effect authorized by the durable Resume permit lookup during rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveRollbackAction<P> {
    Refused,
    VerifyOriginal,
    FenceResume(P),
}

// Rule — Only an applied or replayed permit lookup authorizes checking the original or fencing the exact retained Resume.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_rollback_lookup_result(lookup, result),
))]
pub fn revive_rollback_lookup<P>(lookup: Confirmed<Option<P>>) -> ReviveRollbackAction<P> {
    match lookup {
        Confirmed::Applied(None) | Confirmed::Replayed(None) => ReviveRollbackAction::VerifyOriginal,
        Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
            ReviveRollbackAction::FenceResume(permit)
        }
        Confirmed::StaleFence | Confirmed::Superseded => ReviveRollbackAction::Refused,
    }
}

/// The original stop readback determines whether rollback must also examine the attempted successor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveOriginalStop<E> {
    Verified,
    VerifyReplacement,
    Refused(E),
}

// Rule — An affirmative original stop is final. An inconclusive original permits replacement recovery only after Resume is fenced.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_original_stop_result(resume_fenced, observed, result),
))]
pub fn revive_original_stop<E>(
    resume_fenced: bool,
    observed: Result<(), E>,
) -> ReviveOriginalStop<E> {
    match observed {
        Ok(()) => ReviveOriginalStop::Verified,
        Err(error) => {
            if resume_fenced {
                ReviveOriginalStop::VerifyReplacement
            } else {
                ReviveOriginalStop::Refused(error)
            }
        }
    }
}

/// Borrow the exact claim and restore observations for one rollback attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackClaim<'a> {
    pub resource: &'a OperationResource,
    pub claimed_sandbox: &'a str,
    pub observed_sandbox: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub status: SandboxStatus,
    pub generation: u64,
    pub high_water: u64,
    pub operation: &'a str,
    pub restore: Option<(&'a str, bool)>,
}

// Rule — Only this Reviving Sandbox and its current rollback generation may proceed, with no pending or matching restore pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_rollback_claim_result(claim, result)))]
pub fn revive_rollback_claim(claim: ReviveRollbackClaim<'_>) -> bool {
    if !matches!(claim.resource, OperationResource::Sandbox)
        || claim.claimed_sandbox != claim.observed_sandbox
        || !matches!(claim.kind, MajorOpKind::ReviveSandbox)
        || !matches!(claim.phase, OpExecPhase::FencingRollback)
        || !matches!(claim.status, SandboxStatus::Reviving)
        || claim.generation != claim.high_water
    {
        return false;
    }
    !revive_restore_pin(claim.restore, claim.operation)
}

/// Rule — Bind Revive rollback evidence to the same Sandbox, operation, fence and exact allocation coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures revive_rollback_allocation_rule(observed, requested, matched),
))]
pub fn revive_rollback_allocation_matches(
    observed: &OperationContext,
    requested: &OperationContext,
) -> bool {
    let (
        QuiescenceTarget::Allocation { allocation_id, claim, controller },
        QuiescenceTarget::Allocation {
            allocation_id: expected, claim: expected_claim, controller: expected_controller,
        },
    ) = (&observed.quiescence_target, &requested.quiescence_target) else {
        return false;
    };
    let observed_lease = observed.lease.observe();
    let requested_lease = requested.lease.observe();
    observed.sandbox_id.as_str() == requested.sandbox_id.as_str()
        && observed_lease.id == requested_lease.id
        && observed_lease.fence == requested_lease.fence
        && allocation_id.as_str() == expected.as_str()
        && provider_object_frame_matches(projected_provider_object(claim), projected_provider_object(expected_claim))
        && provider_object_frame_matches(projected_provider_object(controller), projected_provider_object(expected_controller))
}

/// Rule — Missing quiescence yields a stale result before selecting the exact Revive failure for a confirmed rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_rollback_failure_rule(proof, cause, codes, conflict, result),
))]
pub fn revive_rollback_failure<P, C, E>(
    proof: Option<P>,
    cause: RollbackCause,
    codes: (C, C),
    conflict: E,
) -> Result<Option<(P, C)>, E> {
    let Some(proof) = proof else {
        return Ok(None);
    };
    let code = match cause {
        RollbackCause::Deadline => codes.0,
        RollbackCause::EffectRefused => codes.1,
        RollbackCause::CreateCredentialExpiry => return Err(conflict),
    };
    Ok(Some((proof, code)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveRollbackSourceDecision<B, H> {
    Yield,
    MissingRuntime,
    MissingHome,
    Stop { binding: B, home: H },
}

// Rule — Confirm rollback custody before selecting the exact suspended runtime and Home in refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_rollback_source_result(claim, binding, home, result),
))]
pub fn select_revive_rollback_source<B, H>(
    claim: ReviveRollbackClaim<'_>,
    binding: Option<B>,
    home: Option<H>,
) -> ReviveRollbackSourceDecision<B, H> {
    if !revive_rollback_claim(claim) {
        return ReviveRollbackSourceDecision::Yield;
    }
    match (binding, home) {
        (None, _) => ReviveRollbackSourceDecision::MissingRuntime,
        (Some(_), None) => ReviveRollbackSourceDecision::MissingHome,
        (Some(binding), Some(home)) => ReviveRollbackSourceDecision::Stop { binding, home },
    }
}

/// The forward lifecycle transition to publish under current custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ForwardPublication {
    Pause,
    Revive,
}

// Rule — Only Pause and Revive forward completions require the terminal write-time custody check.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures forward_publication_result(before, after, plan)))]
pub fn forward_publication(
    before: SandboxStatus,
    after: SandboxStatus,
) -> Option<ForwardPublication> {
    if pause_publication_needs_current_custody(before, after) {
        Some(ForwardPublication::Pause)
    } else if matches!((before, after), (SandboxStatus::Reviving, SandboxStatus::Active)) {
        Some(ForwardPublication::Revive)
    } else {
        None
    }
}

/// The complete retained runtime binding used to reconcile a confirmed stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackBinding<'a> {
    pub runtime_id: &'a str,
    pub image: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

/// The parent fields reread under the terminal transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackParent<'a> {
    pub status: SandboxStatus,
    pub runtime_bound: bool,
    pub updated_at: Option<u64>,
    pub binding: Option<ReviveRollbackBinding<'a>>,
    pub home: Option<&'a str>,
}

/// The retained source and the generation observed stopped by this operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackSource<'a> {
    pub binding: ReviveRollbackBinding<'a>,
    pub home: &'a str,
    pub stopped_generation: u64,
    pub attempt_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveRollbackPublication {
    KeepSource,
    AdvanceSource(u64),
}

// Rule — With the exact retained parent and a current event time, retain the stopped
// predecessor or advance the source to the exact stopped replacement generation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures revive_rollback_publication_result(parent, source, at, plan),
))]
pub fn revive_rollback_publication(
    parent: ReviveRollbackParent<'_>,
    source: ReviveRollbackSource<'_>,
    at: Option<u64>,
) -> Option<ReviveRollbackPublication> {
    let (Some(binding), Some(home), Some(updated_at), Some(at)) =
        (parent.binding, parent.home, parent.updated_at, at)
    else {
        return None;
    };
    let boot_matches = match (binding.boot, source.binding.boot) {
        (Some(current), Some(expected)) => current == expected,
        (None, None) => true,
        _ => false,
    };
    if !matches!(parent.status, SandboxStatus::Reviving)
        || parent.runtime_bound
        || at < updated_at
        || home != source.home
        || binding.runtime_id != source.binding.runtime_id
        || binding.image != source.binding.image
        || !boot_matches
        || binding.generation != source.binding.generation
        || binding.bound_at != source.binding.bound_at
    {
        return None;
    }
    if binding.generation == Some(source.stopped_generation) {
        Some(ReviveRollbackPublication::KeepSource)
    } else if source.stopped_generation == source.attempt_generation {
        Some(ReviveRollbackPublication::AdvanceSource(
            source.stopped_generation,
        ))
    } else {
        None
    }
}

// Rule — Publish only when the stored and dispatched credential renewals agree, including absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_renewal_result(stored, dispatched, result)))]
pub fn revive_renewal_matches(stored: Option<u64>, dispatched: Option<u64>) -> bool {
    stored == dispatched
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveStartRefusal {
    CustodyLost,
    ChangedImage,
    MissingHome,
}

/// Rule — Retain the exact source, Home and lease after custody, image and Home checks in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_start_source_rule(status, sandboxes, generations, runtime_bound, image, source, home, lease, result),
))]
pub fn revive_start_source<B, H, L>(
    status: SandboxStatus,
    sandboxes: (&str, &str),
    generations: (u64, u64, u64),
    runtime_bound: bool,
    image: &str,
    source: Option<(&str, B)>,
    home: Option<H>,
    lease: Option<(MajorOpKind, L)>,
) -> Result<(B, H, L), ReviveStartRefusal> {
    if !matches!(status, SandboxStatus::Reviving)
        || sandboxes.0 != sandboxes.1
        || generations.0 != generations.1
        || generations.0 != generations.2
        || runtime_bound
    {
        return Err(ReviveStartRefusal::CustodyLost);
    }
    let Some((stored_image, source)) = source else {
        return Err(ReviveStartRefusal::ChangedImage);
    };
    if stored_image != image {
        return Err(ReviveStartRefusal::ChangedImage);
    }
    let Some(home) = home else {
        return Err(ReviveStartRefusal::MissingHome);
    };
    let Some((MajorOpKind::ReviveSandbox, lease)) = lease else {
        return Err(ReviveStartRefusal::CustodyLost);
    };
    Ok((source, home, lease))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveStartAdmissionError<E> {
    Home(E),
    ChangedAdmission,
}

/// Rule — Preserve the Home verification error, then require a nonempty admitted image and advancing generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_start_admission_rule(verified_home, image, generation, source_generation, result),
))]
pub fn qualify_revive_start_admission<E>(
    verified_home: Result<(), E>,
    image: &str,
    generation: u64,
    source_generation: u64,
) -> Result<(), ReviveStartAdmissionError<E>> {
    if let Err(error) = verified_home {
        return Err(ReviveStartAdmissionError::Home(error));
    }
    if image.is_empty() || generation <= source_generation {
        return Err(ReviveStartAdmissionError::ChangedAdmission);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveActiveParent<'a, Pause> {
    pub status: SandboxStatus,
    pub lease: Option<&'a ActiveOpLease>,
    pub home_resume_pause: Option<Option<&'a Pause>>,
    pub suspended: Option<&'a RuntimeBinding>,
    pub generation: u64,
    pub scope_floor: Option<u64>,
    pub last_grant_floor: Option<u64>,
    pub credential_generation: Option<u64>,
}

/// Rule — A stored scope overrides the last grant's credential generation floor, including an explicit zero.
#[cfg_attr(verus_keep_ghost, verus_spec(floor =>
    ensures service_access_floor_rule(scope, last_grant, floor),
))]
pub fn service_access_floor(scope: Option<u64>, last_grant: Option<u64>) -> u64 {
    match (scope, last_grant) {
        (Some(scope), _) => scope,
        (None, Some(grant)) => grant,
        (None, None) => 0,
    }
}

/// Rule — Allow the exact held Revive to publish the same suspended image and a newer boot with its recorded credential and time bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_active_parent_rule(parent, requested, binding, times, accepted),
))]
pub fn revive_active_parent_matches<Pause>(
    parent: ReviveActiveParent<'_, Pause>,
    requested: &ActiveOpLease,
    binding: &RuntimeBinding,
    times: (Option<u64>, Option<u64>),
) -> bool {
    let Some(lease) = parent.lease else {
        return false;
    };
    let Some(suspended) = parent.suspended else {
        return false;
    };
    let (Some(at), Some(bound)) = times else {
        return false;
    };
    let requested_fields = requested.observe();
    let newer_boot = match (&binding.boot_id, &suspended.boot_id) {
        (Some(new), Some(old)) => new.as_str() != old.as_str(),
        (Some(_), None) => true,
        _ => false,
    };
    let newer_generation = match suspended.provision_generation {
        Some(previous) => parent.generation > previous,
        None => true,
    };
    let floor = service_access_floor(parent.scope_floor, parent.last_grant_floor);
    let credential_ready = floor == 0
        || matches!(parent.credential_generation, Some(current) if current > floor);
    matches!(parent.status, SandboxStatus::Reviving)
        && matches!(requested_fields.kind, MajorOpKind::ReviveSandbox)
        && matches!(requested_fields.phase, OpExecPhase::Executing)
        && lease.renews(requested)
        && requested.renews(lease)
        && matches!(parent.home_resume_pause, Some(None))
        && binding.valid_boot_id()
        && cma_runtime_wire::provider_finality::identifier(binding.runtime_id.as_str())
        && cma_runtime_wire::provider_finality::identifier(binding.runtime_version.as_str())
        && binding.provision_generation == Some(parent.generation)
        && credential_ready
        && at >= bound
        && binding.runtime_id.as_str() == suspended.runtime_id.as_str()
        && binding.runtime_version.as_str() == suspended.runtime_version.as_str()
        && newer_generation
        && newer_boot
}

// Rule — Publish only the retained image at the admitted handle and generation on a valid Revive row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_active_source_rule(status, source, handle, generations, at, pending_credential, result),
))]
pub fn revive_active_source<'a>(
    status: SandboxStatus,
    source: Option<(&str, &'a str)>,
    handle: &str,
    generations: (u64, u64),
    at: Option<u64>,
    pending_credential: bool,
) -> Option<&'a str> {
    let Some((source_handle, image)) = source else {
        return None;
    };
    if !matches!(status, SandboxStatus::Reviving)
        || source_handle != handle
        || generations.0 != generations.1
        || at.is_none()
        || pending_credential
    {
        return None;
    }
    Some(image)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveCredentialPublication<'a, A> {
    Keep,
    Refuse,
    Install { authority: A, revoke: Option<&'a str> },
}

// Rule — Install the exact renewal and append the prior key only if it is not already queued.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_credential_publication_rule(current, renewed, queued_keys@, result),
))]
pub fn revive_credential_publication<'a, A>(
    current: Option<&'a str>,
    renewed: Option<(&str, A)>,
    queued_keys: &[&str],
) -> ReviveCredentialPublication<'a, A> {
    let Some((renewed, authority)) = renewed else {
        return ReviveCredentialPublication::Keep;
    };
    if matches!(current, Some(current) if current == renewed) {
        return ReviveCredentialPublication::Refuse;
    }
    let revoke = match current {
        Some(key) if revive_roster_index(queued_keys, key).is_none() => Some(key),
        _ => None,
    };
    ReviveCredentialPublication::Install { authority, revoke }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RevivePublicationEvent<'a, A> {
    BecameActive,
    Revived,
    CredentialChanged(u64),
    AgentStatusChanged(&'a A, AgentStatus),
}

/// Rule — Publish the status and Revived events before the optional credential event and every Agent outcome in order.
#[cfg_attr(verus_keep_ghost, verus_spec(events =>
    ensures revive_publication_events_rule(renewed, agents@, events@),
))]
pub fn revive_publication_events<'a, A>(
    renewed: Option<u64>,
    agents: &[(&'a A, AgentStatus)],
) -> Vec<RevivePublicationEvent<'a, A>> {
    let mut events = Vec::new();
    events.push(RevivePublicationEvent::BecameActive);
    events.push(RevivePublicationEvent::Revived);
    if let Some(generation) = renewed {
        events.push(RevivePublicationEvent::CredentialChanged(generation));
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents@.len(),
        events@ == revive_publication_event_prefix(renewed, agents@, index as int),
        decreases agents@.len() - index,
    ))]
    while index < agents.len() {
        let (agent, status) = agents[index];
        events.push(RevivePublicationEvent::AgentStatusChanged(agent, status));
        index += 1;
    }
    events
}

// Rule — The original credential state and the pending renewal must both
// survive the read that immediately precedes publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_credential_comparison_one_answer(stored, prepared, same),
    ensures revive_publication_credential_result(stored, prepared, renewal, dispatched, same, result),
))]
pub fn revive_publication_credential_matches<'a, C, F: FnOnce(&'a C, &'a C) -> bool>(
    stored: &'a C,
    prepared: &'a C,
    renewal: Option<u64>,
    dispatched: Option<u64>,
    same: F,
) -> bool {
    same(stored, prepared) && revive_renewal_matches(renewal, dispatched)
}

/// Rule — Refuse a changed credential before verifying the receipt, and prepare the write only for the exact verified receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_guarded_publication_one_answer(credential_matches, verify, prepare),
    ensures revive_guarded_publication_rule(credential_matches, conflict, verify, prepare, result),
))]
pub fn revive_guarded_publication<V, M, E, F, G>(
    credential_matches: bool,
    conflict: E,
    verify: F,
    prepare: G,
) -> Result<M, E>
where
    F: FnOnce() -> Result<V, E>,
    G: FnOnce(V) -> Result<M, E>,
{
    if !credential_matches {
        return Err(conflict);
    }
    let verified = verify()?;
    prepare(verified)
}

// Rule — An image update can follow a confirmed publication unless its mutation explicitly has no pending update. An absent mutation observation requires checking the committed row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_image_update_followup_result(published, pending_update, result)))]
pub fn revive_continues_image_update(
    published: Confirmed<()>,
    pending_update: Option<bool>,
) -> bool {
    matches!(published, Confirmed::Applied(()) | Confirmed::Replayed(()))
        && !matches!(pending_update, Some(false))
}

// Rule — Reserve a predecessor stop only for the original runtime-loss operation under live custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_predecessor_reservation_one_answer(kind, sandbox@, operation@, revision, current),
    ensures revive_predecessor_reservation_boot_result(kind, sandbox@, operation@, revision, boot, current, result),
))]
pub fn revive_predecessor_reservation_boot<'a, C: Fn() -> bool>(
    kind: MajorOpKind,
    sandbox: &[u8],
    operation: &[u8],
    revision: u64,
    boot: Option<&'a str>,
    current: C,
) -> Option<&'a str> {
    if !cma_sandbox_domain::lease::runtime_loss::runtime_loss_revive(
        kind, sandbox, operation, revision,
    ) || !current()
    {
        return None;
    }
    boot
}

// Rule — A Suspend permit must name the controller UID recorded on the retained Home.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures revive_predecessor_controller_result(permit, retained, matches),
))]
pub fn revive_predecessor_controller_matches(permit: &str, retained: &str) -> bool {
    permit == retained
}

// Rule — A stopped observation belongs to the retained controller, Home, image
// and generation, and names the provider revision that was inspected.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_stopped_predecessor_result(controller, home, generation, image, version, accepted),
))]
pub fn revive_stopped_predecessor_matches(
    controller: (&str, &str),
    home: (Option<&str>, &str),
    generation: (u64, u64),
    image: (Option<&str>, &str),
    version: &str,
) -> bool {
    let home_matches = match home.0 {
        Some(retained) => retained == home.1,
        None => false,
    };
    let image_matches = match image.0 {
        Some(retained) => retained == image.1,
        None => false,
    };
    controller.0 == controller.1
        && home_matches
        && generation.0 == generation.1
        && image_matches
        && !version.is_empty()
}

// Rule — Every Agent being published must retain both the original Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_roster_parent_rule(parent, roster@, accepted)))]
pub fn revive_roster_parent_matches(parent: (&str, &str), roster: &[(&str, &str)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= roster@.len(),
            forall|i: int| 0 <= i < index ==>
                (#[trigger] roster@[i]).0@ == parent.0@ && roster@[i].1@ == parent.1@,
        decreases roster@.len() - index,
    ))]
    while index < roster.len() {
        let (sandbox, owner) = roster[index];
        if sandbox != parent.0 || owner != parent.1 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveCredentialInput<Managed, Current> {
    Issue { manager: Managed, generation: u64 },
    Reuse(Current),
    Refuse,
}

/// Rule — An admitted Revive renewal requires its issuer. Otherwise reuse the exact current authority only when nothing is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_credential_input_rule(admitted, managed, current, pending, result),
))]
pub fn revive_credential_input<Managed, Current>(
    admitted: Option<u64>,
    managed: Option<Managed>,
    current: Option<Current>,
    pending: bool,
) -> ReviveCredentialInput<Managed, Current> {
    match (admitted, managed, current) {
        (Some(generation), Some(manager), _) => ReviveCredentialInput::Issue {
            manager,
            generation,
        },
        (None, _, Some(authority)) if !pending => ReviveCredentialInput::Reuse(authority),
        _ => ReviveCredentialInput::Refuse,
    }
}

/// Rule — A retained reopen batch requires the live lease and the exact authority for its attempt and receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures retained_reopen_live_claim_rule(claim, receiver, now_ms, accepted),
))]
pub fn retained_reopen_live_claim(
    claim: RetainedReopenClaim<'_>,
    receiver: ReviveReceiverIdentity<'_>,
    now_ms: i64,
) -> bool {
    let lease = claim.lease.observe();
    let (kind, phase, deadline) = match claim.attempt {
        RetainedReopenAttempt::Revive => {
            (MajorOpKind::ReviveSandbox, OpExecPhase::Executing, lease.deadline_ms)
        }
        RetainedReopenAttempt::UpdateTarget => {
            (MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, lease.deadline_ms)
        }
        RetainedReopenAttempt::UpdateRollback(deadline) => {
            (MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, deadline)
        }
    };
    let boot = receiver.boot.as_bytes();
    lease.kind as u8 == kind as u8
        && lease.phase as u8 == phase as u8
        && now_ms < lease.until_ms
        && now_ms < deadline
        && claim.owner_epoch != 0
        && !receiver.sandbox.is_empty()
        && receiver.generation != 0
        && boot.len() == 32
        && boot.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool =>
                ensures valid == (48 <= *byte <= 57 || 97 <= *byte <= 102)
            ))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
        && cma_runtime_wire::valid_home_identity(receiver.home)
}

/// Rule — Send a retained Reopen only with the runtime and payload digest recorded at admission.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures retained_reopen_dispatch_rule(computed, admitted, accepted),
))]
pub fn retained_reopen_dispatch_matches(computed: (&str, &str), admitted: (&str, &str)) -> bool {
    let same_runtime = computed.0 == admitted.0;
    let same_payload = computed.1 == admitted.1;
    same_runtime && same_payload
}

/// Rule — Keep the exact status refusal, then require the dispatched boot to be ready for publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_reopen_publication_boot_rule(status, dispatched_boot, observed, credentials_ready, result),
))]
pub fn qualify_retained_reopen_publication_boot<E>(
    status: Result<(), E>,
    dispatched_boot: &str,
    observed: ReviveBoot<'_>,
    credentials_ready: bool,
) -> Result<(), ReviveSuccessorRefusal<E>> {
    if let Err(error) = status {
        return Err(ReviveSuccessorRefusal::Status(error));
    }
    if observed.id == dispatched_boot
        && observed.installation_ready
        && credentials_ready
        && !observed.restore_pending
    {
        Ok(())
    } else {
        Err(ReviveSuccessorRefusal::Boot)
    }
}

/// The original claim, the derived key comparison, and the validated batch
/// material are observed in this order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenConstruction<'a, T, E> {
    Claim(RetainedReopenClaim<'a>, ReviveReceiverIdentity<'a>, i64),
    Key(u64, Option<&'a str>, &'a str, u64),
    Tombstones(Result<T, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenConstructionStep<'a, T, E> {
    DeriveKey,
    ReadRoster {
        key: &'a str,
        write_fence: u64,
        originating_fence: u64,
    },
    Build(T),
    InvalidClaim,
    ChangedOrigin,
    InvalidTombstones(E),
}

/// Rule — Only a live claim derives the original key. Bind that key to
/// the current write fence, and keep the exact validated batch material.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_construction_rule(observed, step)))]
pub fn retained_reopen_construction<'a, T, E>(
    observed: ReopenConstruction<'a, T, E>,
) -> ReopenConstructionStep<'a, T, E> {
    use ReopenConstructionStep::*;
    match observed {
        ReopenConstruction::Claim(claim, receiver, now) => {
            if retained_reopen_live_claim(claim, receiver, now) {
                DeriveKey
            } else {
                InvalidClaim
            }
        }
        ReopenConstruction::Key(originating_fence, derived_origin, key, write_fence) => {
            if originating_fence != 0 && matches!(derived_origin, Some(origin) if origin == key) {
                ReadRoster {
                    key,
                    write_fence,
                    originating_fence,
                }
            } else {
                ChangedOrigin
            }
        }
        ReopenConstruction::Tombstones(Ok(material)) => Build(material),
        ReopenConstruction::Tombstones(Err(error)) => InvalidTombstones(error),
    }
}

/// The exact Agent record and plan stay paired with all borrowed position fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Clone, Copy))]
pub struct ReopenRosterRow<'a, A, P> {
    pub parent: &'a str,
    pub status: AgentStatus,
    pub position: ReviveParticipant<'a>,
    pub planned: (&'a str, &'a str),
    pub agent: A,
    pub plan: P,
}

/// Rule — Sort by the actual Agent ID and qualify every exact position,
/// preserving the whole Agent and plan pair for the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures retained_reopen_roster_rule(sandbox, old(rows)@, final(rows)@, accepted)
))]
pub fn retained_reopen_roster<A, P>(
    sandbox: &str,
    rows: &mut [(&str, ReopenRosterRow<'_, A, P>)],
) -> bool {
    sort_entries(rows);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        ordered_permutation(old(rows)@, rows@),
        forall |i: int| 0 <= i < index ==> #[trigger] retained_reopen_roster_row(sandbox, rows@, i),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let (id, row) = &rows[index];
        let previous = if index == 0 {
            None
        } else {
            Some(rows[index - 1].0)
        };
        if *id != row.position.id
            || !retained_reopen_position_matches(
                (row.parent, sandbox),
                row.status,
                row.position,
                row.planned,
                previous,
            )
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!retained_reopen_roster_row(sandbox, rows@, index as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(retained_reopen_roster_row(sandbox, rows@, index as int));
        }
        index += 1;
    }
    true
}

/// Rule — Validate every directory against the held Home and retain the
/// first of each exact (path, incarnation) pair from the ordered input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_reopen_tombstones_rule(home, entries@, result)))]
pub fn retained_reopen_tombstones(
    home: &str,
    entries: &[(&str, &str, &str)],
) -> Option<Vec<usize>> {
    let mut positions = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= entries.len(),
        valid_reopen_tombstones(home, entries@, index as int),
        positions@ == retained_directory_prefix(entries@, index as int),
        forall |i: int| 0 <= i < positions@.len() ==> #[trigger] positions@[i] < index,
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let (path, incarnation, stored_home) = entries[index];
        let bytes = path.as_bytes();
        if stored_home != home || incarnation.is_empty() || bytes.is_empty() || bytes[0] != b'/' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!valid_reopen_tombstone(home, entries@[index as int]));
                assert(!valid_reopen_tombstones(home, entries@, entries@.len() as int));
            }
            return None;
        }
        if index == 0 || entries[index - 1].0 != path || entries[index - 1].1 != incarnation {
            positions.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(retained_directory_prefix, 2);
            assert(valid_reopen_tombstone(home, entries@[index as int]));
            assert(valid_reopen_tombstones(home, entries@, index as int + 1));
            assert(positions@ == retained_directory_prefix(entries@, index as int + 1));
        }
        index += 1;
    }
    Some(positions)
}

/// The same live guard runs before examining the response and its positions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenVerification<'a, E> {
    Custody {
        admitted: RetainedReopenClaim<'a>,
        observed: RetainedReopenClaim<'a>,
        now_ms: i64,
        identity: (
            (u64, ReviveReceiverIdentity<'a>),
            Option<(u64, ReviveReceiverIdentity<'a>)>,
        ),
    },
    Receipt(Result<(), E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenVerificationStep<E> {
    CheckReceipt,
    Pair,
    Custody(RetainedReopenRefusal),
    Receipt(E),
}

/// Rule — Preserve the stale fence or lost custody before reading the
/// receipt. Only an accepted Wire receipt may supply the ordered outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_verify_rule(observed, step)))]
pub fn retained_reopen_verify<E>(observed: ReopenVerification<'_, E>) -> ReopenVerificationStep<E> {
    match observed {
        ReopenVerification::Custody {
            admitted,
            observed,
            now_ms,
            identity,
        } => match retained_reopen_custody(admitted, observed, now_ms, identity) {
            Ok(()) => ReopenVerificationStep::CheckReceipt,
            Err(error) => ReopenVerificationStep::Custody(error),
        },
        ReopenVerification::Receipt(Ok(())) => ReopenVerificationStep::Pair,
        ReopenVerification::Receipt(Err(error)) => ReopenVerificationStep::Receipt(error),
    }
}

/// Rule — Retain each original position with its own receipt in the exact
/// common prefix. A validated batch has one position for every receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(pairs => ensures retained_reopen_pairs_rule(positions@, outcomes@, pairs@)))]
pub fn retained_reopen_pairs<'a, P, O>(
    positions: &'a [P],
    outcomes: &'a [O],
) -> Vec<(&'a P, &'a O)> {
    let mut pairs = Vec::with_capacity(positions.len().min(outcomes.len()));
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= positions.len(), index <= outcomes.len(),
        pairs.len() == index,
        forall |i: int| 0 <= i < index ==> #[trigger] pairs@[i] == (&positions@[i], &outcomes@[i]),
        decreases positions.len() - index,
    ))]
    while index < positions.len() && index < outcomes.len() {
        pairs.push((&positions[index], &outcomes[index]));
        index += 1;
    }
    pairs
}

/// Rule — Visit every stored Agent in order, selecting exactly the paused
/// entries for the map. The caller retains the original last-entry semantics.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures retained_reopen_paused_rule(statuses@, selected@)))]
pub fn retained_reopen_paused(statuses: &[AgentStatus]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= statuses.len(),
        positions@ == retained_paused_prefix(statuses@, index as int),
        forall |i: int| 0 <= i < positions@.len() ==> #[trigger] positions@[i] < index,
        decreases statuses.len() - index,
    ))]
    while index < statuses.len() {
        if matches!(statuses[index], AgentStatus::Paused) {
            positions.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(retained_paused_prefix, 2);
            assert(positions@ == retained_paused_prefix(statuses@, index as int + 1));
        }
        index += 1;
    }
    positions
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenPublication<'a, T, E> {
    Handle(&'a str, &'a str),
    Verified(Result<T, E>),
    Roster {
        sandbox: &'a str,
        paused_count: usize,
        positions: &'a [(
            ReviveParticipant<'a>,
            Option<(&'a str, ReviveParticipant<'a>)>,
        )],
        material: T,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenPublicationStep<T, E> {
    Verify,
    CheckRoster(T),
    Publish(T),
    ChangedHandle,
    InvalidReceipt(E),
    ChangedRoster,
}

/// Rule — The handle is checked first. The verified receipt precedes the
/// full paused roster, and only the matching roster releases its material.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_publication_rule(observation, step)))]
pub fn retained_reopen_publication<T, E>(
    observation: ReopenPublication<'_, T, E>,
) -> ReopenPublicationStep<T, E> {
    use ReopenPublicationStep::*;
    match observation {
        ReopenPublication::Handle(runtime, current) if runtime == current => Verify,
        ReopenPublication::Handle(_, _) => ChangedHandle,
        ReopenPublication::Verified(Ok(material)) => CheckRoster(material),
        ReopenPublication::Verified(Err(error)) => InvalidReceipt(error),
        ReopenPublication::Roster {
            sandbox,
            paused_count,
            positions,
            material,
        } => {
            if revive_participant_roster_matches(sandbox, paused_count, positions) {
                Publish(material)
            } else {
                ChangedRoster
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenAdmission<R, D, T, E> {
    Receiver(Result<R, E>),
    Payload(Result<D, E>),
    Durable(Confirmed<()>),
    Stopped(Result<(), E>),
    Finished(Option<T>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenAdmissionStep<R, D, T, E> {
    Encode(R),
    Confirm(D),
    Stop,
    Send,
    Complete(T),
    Refused(E),
    Lost,
}

/// Rule — Only the confirmed dispatch can enter Stop, and only a successful Stop releases the batch.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_admission_rule(observation, step)))]
pub fn retained_reopen_admission<R, D, T, E>(
    observation: ReopenAdmission<R, D, T, E>,
) -> ReopenAdmissionStep<R, D, T, E> {
    use ReopenAdmissionStep::*;
    match observation {
        ReopenAdmission::Receiver(Ok(receiver)) => Encode(receiver),
        ReopenAdmission::Receiver(Err(error)) => Refused(error),
        ReopenAdmission::Payload(Ok(dispatch)) => Confirm(dispatch),
        ReopenAdmission::Payload(Err(error)) => Refused(error),
        ReopenAdmission::Durable(Confirmed::Applied(())) | ReopenAdmission::Durable(Confirmed::Replayed(())) => Stop,
        ReopenAdmission::Durable(Confirmed::StaleFence | Confirmed::Superseded) => Lost,
        ReopenAdmission::Stopped(Ok(())) => Send,
        ReopenAdmission::Stopped(Err(error)) => Refused(error),
        ReopenAdmission::Finished(Some(receipt)) => Complete(receipt),
        ReopenAdmission::Finished(None) => Lost,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenDelivery<P, T, E> {
    Prepared(Result<Option<P>, E>),
    Completed(Option<T>),
    Confirmed(Result<Option<Result<T, E>>, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenDeliveryStep<P, T, E> {
    Run(P),
    Complete(T),
    Return(T),
    Direct,
    Refused(E),
    Lost,
}

/// Rule — Preserve the prepared or direct receiver path, its custody and the exact send result.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_delivery_rule(observation, step)))]
pub fn retained_reopen_delivery<P, T, E>(
    observation: ReopenDelivery<P, T, E>,
) -> ReopenDeliveryStep<P, T, E> {
    use ReopenDeliveryStep::*;
    match observation {
        ReopenDelivery::Prepared(Ok(Some(receiver))) => Run(receiver),
        ReopenDelivery::Prepared(Ok(None)) => Direct,
        ReopenDelivery::Prepared(Err(error)) => Refused(error),
        ReopenDelivery::Completed(Some(receipt)) => Complete(receipt),
        ReopenDelivery::Completed(None) => Lost,
        ReopenDelivery::Confirmed(Ok(Some(Ok(receipt)))) => Return(receipt),
        ReopenDelivery::Confirmed(Ok(Some(Err(error)))) => Refused(error),
        ReopenDelivery::Confirmed(Err(error)) => Refused(error),
        ReopenDelivery::Confirmed(Ok(None)) => Lost,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenSend<'a, D, R, S, T, E> {
    Encoded(Result<D, E>),
    Dispatch((&'a str, &'a str), (&'a str, &'a str)),
    Receiver(Option<R>),
    Transmitted(Result<T, E>),
    Receipt(Result<Option<S>, E>),
    Fetched(Result<S, E>),
    Validated(Result<T, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenSendStep<D, R, S, T, E> {
    Compare(D),
    ReadReceiver,
    Transmit(R),
    CheckReceipt(T),
    Observe(S),
    UseFetched(S),
    Complete(T),
    MissingReceiver,
    Fetch,
    Refused(E),
    ChangedDispatch,
}

/// Rule — Recheck the admitted dispatch, require provenance, then validate the receipt and its status.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_send_rule(observation, step)))]
pub fn retained_reopen_send<D, R, S, T, E>(
    observation: ReopenSend<'_, D, R, S, T, E>,
) -> ReopenSendStep<D, R, S, T, E> {
    use ReopenSendStep::*;
    match observation {
        ReopenSend::Encoded(Ok(dispatch)) => Compare(dispatch),
        ReopenSend::Encoded(Err(error)) => Refused(error),
        ReopenSend::Dispatch(computed, admitted) => {
            if retained_reopen_dispatch_matches(computed, admitted) {
                ReadReceiver
            } else {
                ChangedDispatch
            }
        }
        ReopenSend::Receiver(Some(receiver)) => Transmit(receiver),
        ReopenSend::Receiver(None) => MissingReceiver,
        ReopenSend::Transmitted(Ok(response)) => CheckReceipt(response),
        ReopenSend::Transmitted(Err(error)) => Refused(error),
        ReopenSend::Receipt(Ok(Some(status))) => Observe(status),
        ReopenSend::Receipt(Ok(None)) => Fetch,
        ReopenSend::Receipt(Err(error)) => Refused(error),
        ReopenSend::Fetched(Ok(status)) => UseFetched(status),
        ReopenSend::Fetched(Err(error)) => Refused(error),
        ReopenSend::Validated(Ok(receipt)) => Complete(receipt),
        ReopenSend::Validated(Err(error)) => Refused(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenAgentPostimage<'a, A, O, F, T, E> {
    Selected {
        current: Option<(&'a A, ReviveAgentPublicationState)>,
        generation: u64,
        outcome: Result<O, F>,
        at: &'a str,
    },
    Applied(Result<A, E>, Option<u64>),
    Validated(Result<(), E>, T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenAgentPostimageStep<'a, A, O, F, T, E> {
    Open {
        current: &'a A,
        expected_revision: u64,
        at: &'a str,
        receipt: O,
        generation: u64,
        sequence: Option<u64>,
        from: AgentStatus,
        to: AgentStatus,
    },
    Fail {
        current: &'a A,
        expected_revision: u64,
        at: &'a str,
        receipt: F,
        revision: u64,
        sequence: Option<u64>,
        from: AgentStatus,
        to: AgentStatus,
    },
    SetSequence(A, u64),
    Publish(T),
    Conflict,
    Model(E),
    SequenceConflict,
}

/// Rule — Choose the exact opened or failed postimage and preserve transition,
/// sequence and validation refusal priority before yielding the mutation.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retained_reopen_agent_postimage_rule(observation, step)))]
pub fn retained_reopen_agent_postimage<'a, A, O, F, T, E>(
    observation: ReopenAgentPostimage<'a, A, O, F, T, E>,
) -> ReopenAgentPostimageStep<'a, A, O, F, T, E> {
    use ReopenAgentPostimageStep::*;
    match observation {
        ReopenAgentPostimage::Selected { current: None, .. } => Conflict,
        ReopenAgentPostimage::Selected { current: Some((current, state)), generation, outcome, at } => {
            match revive_agent_publication(state, generation, outcome) {
                ReviveAgentPublication::Conflict => Conflict,
                ReviveAgentPublication::Opened { receipt, generation, sequence } => Open {
                    current,
                    expected_revision: state.revision,
                    at,
                    receipt,
                    generation,
                    sequence,
                    from: state.status,
                    to: AgentStatus::Ready,
                },
                ReviveAgentPublication::Fault { receipt, revision, sequence } => Fail {
                    current,
                    expected_revision: state.revision,
                    at,
                    receipt,
                    revision,
                    sequence,
                    from: state.status,
                    to: AgentStatus::Failed,
                },
            }
        }
        ReopenAgentPostimage::Applied(Err(error), _) => Model(error),
        ReopenAgentPostimage::Applied(Ok(_), None) => SequenceConflict,
        ReopenAgentPostimage::Applied(Ok(agent), Some(sequence)) => SetSequence(agent, sequence),
        ReopenAgentPostimage::Validated(Err(error), _) => Model(error),
        ReopenAgentPostimage::Validated(Ok(()), material) => Publish(material),
    }
}

/// Rule — The last paused row for each ID wins. Count each ID once and
/// answer every requested slot in its original order, including misses.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_reopen_paused_lookup_rule(rows@, requested@, result),
))]
pub fn retained_reopen_paused_lookup(
    rows: &[&str],
    requested: &[&str],
) -> (usize, Vec<Option<usize>>) {
    let mut count = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        count <= index,
        count as int == retained_paused_count(rows@, index as int),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let mut later = index + 1;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            index < rows.len(), index < later, later <= rows.len(),
            forall |i: int| index < i < later ==> (#[trigger] rows@[i])@ != rows@[index as int]@,
            decreases rows.len() - later,
        ))]
        while later < rows.len() && rows[later] != rows[index] {
            later += 1;
        }
        if later == rows.len() {
            count += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(retained_paused_count, 2);
            assert((later == rows.len()) == retained_paused_last(rows@, index as int));
            assert(count as int == retained_paused_count(rows@, index as int + 1));
        }
        index += 1;
    }

    let mut selected = Vec::with_capacity(requested.len());
    let mut slot = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        slot <= requested.len(), selected.len() == slot,
        forall |i: int| 0 <= i < slot
            ==> retained_paused_selection(rows@, requested@[i], #[trigger] selected@[i]),
        decreases requested.len() - slot,
    ))]
    while slot < requested.len() {
        let mut end = rows.len();
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            end <= rows.len(), slot < requested.len(),
            forall |i: int| end <= i < rows.len() ==> (#[trigger] rows@[i])@ != requested@[slot as int]@,
            decreases end,
        ))]
        while end > 0 && rows[end - 1] != requested[slot] {
            end -= 1;
        }
        let position = if end == 0 { None } else { Some(end - 1) };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(retained_paused_selection(rows@, requested@[slot as int], position));
        }
        selected.push(position);
        slot += 1;
    }
    (count, selected)
}

/// Rule — A zero originating fence never supplies a supervisor key.
/// Retain the exact positive fence across ownership takeover.
#[cfg_attr(verus_keep_ghost, verus_spec(origin =>
    ensures retained_reopen_origin_rule(fence, origin),
))]
pub fn retained_reopen_origin(fence: u64) -> Option<u64> {
    if fence == 0 {
        None
    } else {
        Some(fence)
    }
}
