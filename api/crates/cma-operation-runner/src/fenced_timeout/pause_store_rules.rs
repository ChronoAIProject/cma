//! Claim, publication and restoration decisions for the retained Pause stores.

use super::context::derive_supervisor_key;
use super::driver_rules::{quiescence_match_key, quiescence_proof_matches, QuiescenceKeyFields};
use super::pause_rules::{
    pause_action, pause_cancellation_binding, pause_cancellation_runtime_ready, PauseAction,
};
use super::revive_rules::{forward_publication, ForwardPublication};
use super::QuiescenceProof;
use super::{Confirmed, OperationContext, OperationResource, QuiescenceEvidence, RollbackCause};
use crate::receiver::{receiver_claim_context_matches, receiver_operation_renews, ReceiverClaim};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::RuntimeBinding,
    status::{AgentStatus, SandboxStatus},
    SandboxModelError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_store_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseClaimRequest<'a> {
    InvalidMember,
    InvalidPause,
    Read(&'a ActiveOpLease),
}

/// Rule — An expired Pause claim first requires a nonempty member and then the expected Pausing Sandbox's numbered Pause lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_claim_request_result(member, status, expected, result)))]
pub fn pause_claim_request<'a>(
    member: &str,
    status: SandboxStatus,
    expected: Option<&'a ActiveOpLease>,
) -> PauseClaimRequest<'a> {
    if member.is_empty() {
        return PauseClaimRequest::InvalidMember;
    }
    match expected {
        Some(expected)
            if matches!(status, SandboxStatus::Pausing)
                && matches!(expected.observe().kind, MajorOpKind::PauseSandbox) =>
        {
            PauseClaimRequest::Read(expected)
        }
        _ => PauseClaimRequest::InvalidPause,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseClaimRead<'a> {
    Superseded,
    StaleFence,
    CompareRow,
    SampleClock(&'a ActiveOpLease),
}

/// Rule — A missing stored lease is superseded and a different fence wins before the full locked-row comparison; exact row identity permits a clock read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_claim_read_result(expected, stored, row_equal, result)))]
pub fn pause_claim_read<'a>(
    expected: &ActiveOpLease,
    stored: Option<&'a ActiveOpLease>,
    row_equal: Option<bool>,
) -> PauseClaimRead<'a> {
    let Some(stored) = stored else {
        return PauseClaimRead::Superseded;
    };
    if stored.observe().fence != expected.observe().fence {
        return PauseClaimRead::StaleFence;
    }
    match row_equal {
        None => PauseClaimRead::CompareRow,
        Some(true) if stored.renews(expected) && expected.renews(stored) => {
            PauseClaimRead::SampleClock(stored)
        }
        Some(_) => PauseClaimRead::Superseded,
    }
}

/// The originating authority and actual qualifying lease observed under the locked Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseMarkerAuthority<'a> {
    pub admitted: ReceiverClaim<'a>,
    pub lease: &'a ActiveOpLease,
    pub cause: Option<RollbackCause>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PauseMarkerRead<'a> {
    Superseded,
    StaleFence,
    SampleClock {
        lease: &'a ActiveOpLease,
        stored_cause: Option<RollbackCause>,
    },
}

/// Rule — A mismatched stored fence wins over absent authority; only the matching admitted receiver and exact current lease may sample the marker clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_marker_read_result(requested, stored, authority, result)))]
pub fn pause_marker_read<'a>(
    requested: ReceiverClaim<'_>,
    stored: Option<&ActiveOpLease>,
    authority: Option<PauseMarkerAuthority<'a>>,
) -> PauseMarkerRead<'a> {
    let Some(stored) = stored else {
        return PauseMarkerRead::Superseded;
    };
    if stored.observe().fence != requested.lease.observe().fence {
        return PauseMarkerRead::StaleFence;
    }
    let Some(authority) = authority else {
        return PauseMarkerRead::Superseded;
    };
    if stored.renews(authority.lease)
        && authority.lease.renews(stored)
        && receiver_claim_context_matches(authority.admitted, requested)
        && authority.admitted.epoch == requested.epoch
        && (authority.lease.renews(requested.lease)
            || authority.lease.confirms_rollback_of(requested.lease))
    {
        PauseMarkerRead::SampleClock {
            lease: authority.lease,
            stored_cause: authority.cause,
        }
    } else {
        PauseMarkerRead::Superseded
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseRollbackRow<'a> {
    StaleFence,
    Superseded,
    Replay,
    Stage(&'a ActiveOpLease),
}

/// Rule — A newer write fence has first refusal; otherwise an exact renewed lease can replay an Active row or stage a Pausing row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_rollback_row_result(status, stored, requested, result)))]
pub fn pause_rollback_row<'a>(
    status: SandboxStatus,
    stored: Option<&'a ActiveOpLease>,
    requested: &ActiveOpLease,
) -> PauseRollbackRow<'a> {
    let Some(stored) = stored else {
        return PauseRollbackRow::Superseded;
    };
    if stored.observe().fence > requested.observe().fence {
        return PauseRollbackRow::StaleFence;
    }
    if !stored.renews(requested) {
        return PauseRollbackRow::Superseded;
    }
    match status {
        SandboxStatus::Active => PauseRollbackRow::Replay,
        SandboxStatus::Pausing => PauseRollbackRow::Stage(stored),
        _ => PauseRollbackRow::Superseded,
    }
}

/// Rule — Only the same recorded cause and a complete renewed receiver claim may replay a cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancel_replay_result(recorded, claim, cause, result)))]
pub fn pause_cancel_replay(
    recorded: Option<(ReceiverClaim<'_>, RollbackCause)>,
    claim: ReceiverClaim<'_>,
    cause: RollbackCause,
) -> Confirmed<()> {
    match recorded {
        Some((recorded, reason))
            if reason as u8 == cause as u8 && receiver_operation_renews(recorded, claim) =>
        {
            Confirmed::Replayed(())
        }
        _ => Confirmed::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseParkingObservation<'a, P> {
    pub cohort: &'a P,
    pub id: &'a str,
    pub originating_fence: u64,
}

/// Rule — Stage cancellation only with the exact admitted parking cohort and an observed retained Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancel_stage_source_result(lease, parking, home, result)))]
pub fn pause_cancel_stage_source<'a, P, H>(
    lease: &ActiveOpLease,
    parking: Option<PauseParkingObservation<'a, P>>,
    home: Option<&'a H>,
) -> Option<(&'a P, &'a H)> {
    let lease = lease.observe();
    let parking = parking?;
    if parking.id != lease.id || parking.originating_fence != lease.origin {
        return None;
    }
    Some((parking.cohort, home?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PauseCancellationSource<'a> {
    NoAction,
    ChangedRuntime,
    Fence(&'a RuntimeBinding),
}

/// Rule — Only the exact fenced Pausing Sandbox can cancel; an unrelated action returns no work before a changed runtime can refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancel_source_result(ctx, observed_id, status, runtime, result)))]
pub fn pause_cancel_source<'a>(
    ctx: &OperationContext,
    observed_id: &str,
    status: SandboxStatus,
    runtime: Option<&'a RuntimeBinding>,
) -> PauseCancellationSource<'a> {
    let lease = ctx.lease.observe();
    if !matches!(
        pause_action(
            &ctx.resource,
            ctx.sandbox_id.as_str(),
            observed_id,
            lease.kind,
            lease.phase,
            status
        ),
        PauseAction::ConfirmCancellation
    ) {
        return PauseCancellationSource::NoAction;
    }
    match pause_cancellation_binding(runtime, ctx.runtime_generation) {
        Some(runtime) => PauseCancellationSource::Fence(runtime),
        None => PauseCancellationSource::ChangedRuntime,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseServingStatus<'a, T> {
    pub observed: &'a T,
    pub installed: bool,
    pub credentials_ready: bool,
    pub restore_pending: bool,
}

/// Rule — A present runtime may yield cancellation evidence only when installed, credential-ready and not awaiting restore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_serving_status_result(observed, result)))]
pub fn pause_serving_status<T>(observed: Option<PauseServingStatus<'_, T>>) -> Option<&T> {
    let observed = observed?;
    if pause_cancellation_runtime_ready(
        observed.installed,
        observed.credentials_ready,
        observed.restore_pending,
    ) {
        Some(observed.observed)
    } else {
        None
    }
}

/// Rule — A forward Pause write requires the executing numbered Sandbox Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_forward_write_result(ctx, result)))]
pub fn pause_forward_write(ctx: &OperationContext) -> bool {
    matches!(ctx.resource, OperationResource::Sandbox)
        && matches!(ctx.lease.observe().kind, MajorOpKind::PauseSandbox)
        && matches!(ctx.lease.observe().phase, OpExecPhase::Executing)
}

/// Rule — Request the rollback digest only for the exact fenced Sandbox Pause cancellation write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancel_key_result(ctx, result)))]
pub fn pause_cancel_key(ctx: &OperationContext) -> Option<QuiescenceKeyFields<'_>> {
    if !matches!(ctx.resource, OperationResource::Sandbox)
        || !matches!(ctx.lease.observe().kind, MajorOpKind::PauseSandbox)
    {
        return None;
    }
    quiescence_match_key(ctx)
}

// formal: core — Use pause_cancel_key and the tested derive_supervisor_key digest boundary before qualifying the exact supplied-key Pause proof. | fenced_timeout::pause_store_rules::pause_cancel_write
pub fn pause_cancel_write_context(ctx: &OperationContext, proof: &QuiescenceProof) -> bool {
    let key = pause_cancel_key(ctx).map(derive_supervisor_key);
    pause_cancel_write(
        ctx,
        key.as_ref().map(|key| key.as_str()),
        proof.observation(),
    )
}

/// Rule — A cancellation write requires the numbered Sandbox Pause and matching physical rollback evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancel_write_result(ctx, key, evidence, result)))]
pub fn pause_cancel_write(
    ctx: &OperationContext,
    key: Option<&str>,
    evidence: &QuiescenceEvidence,
) -> bool {
    matches!(ctx.resource, OperationResource::Sandbox)
        && matches!(ctx.lease.observe().kind, MajorOpKind::PauseSandbox)
        && quiescence_proof_matches(ctx, key, evidence)
}

/// Rule — A missing in-flight row is a replay only when the exact stored terminal receipt was found.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_terminal_replay_result(found, result)))]
pub fn pause_terminal_replay(found: bool) -> Confirmed<()> {
    if found {
        Confirmed::Replayed(())
    } else {
        Confirmed::Superseded
    }
}

/// Rule — Only the first application permits effect and event writes in the still-open transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_applied_write_result(observed, result)))]
pub fn pause_applied_write(observed: Confirmed<()>) -> Result<(), Confirmed<()>> {
    match observed {
        Confirmed::Applied(()) => Ok(()),
        other => Err(other),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseTransaction<T, E> {
    Commit(T),
    Abort(Result<Confirmed<()>, E>),
}

/// Rule — Commit only an applied stage with its actual terminal witness; every other staged result is returned after abort.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_transaction_result(staged, terminal, result)))]
pub fn pause_transaction<T, E>(
    staged: Result<Confirmed<()>, E>,
    terminal: Option<T>,
) -> PauseTransaction<T, E> {
    match (staged, terminal) {
        (Ok(Confirmed::Applied(())), Some(terminal)) => PauseTransaction::Commit(terminal),
        (staged, _) => PauseTransaction::Abort(staged),
    }
}

/// Rule — Only an actual released command authorizes its optional wake, preserving the existing notifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_release_wake_result(released, wake, result)))]
pub fn pause_release_wake<T>(released: u64, wake: Option<T>) -> Option<T> {
    if released > 0 {
        wake
    } else {
        None
    }
}

/// Rule — A retained cancellation restores only children in the same owner and Sandbox lineage, Paused at the original generation with no turn or timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_child_cancel_result(parent, owner, child_parent, child_owner, status, generation, claimed, active_turn, turn_timeout, result)))]
pub fn pause_child_cancel(
    parent: &str,
    owner: &str,
    child_parent: &str,
    child_owner: &str,
    status: AgentStatus,
    generation: Option<u64>,
    claimed: u64,
    active_turn: bool,
    turn_timeout: bool,
) -> bool {
    child_parent == parent
        && child_owner == owner
        && matches!(status, AgentStatus::Paused)
        && generation == Some(claimed)
        && !active_turn
        && !turn_timeout
}

/// The exact successful Agent restoration frame for either store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PauseChildRestore {
    pub expected_revision: u64,
    pub revision: u64,
    pub sequence: u64,
    pub set_ready_at: bool,
    pub from: AgentStatus,
    pub to: AgentStatus,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseChildRestoreError {
    Conversation,
    Revision,
    Sequence,
}

/// Rule — Restoration first requires the retained conversation, then increments revision and sequence in order, and initializes the ready time only if absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_child_restore_result(conversation_present, generation_present, ready_time_present, revision, tail, result)))]
pub fn pause_child_restore(
    conversation_present: bool,
    generation_present: bool,
    ready_time_present: bool,
    revision: u64,
    tail: u64,
) -> Result<PauseChildRestore, PauseChildRestoreError> {
    if !conversation_present || !generation_present {
        return Err(PauseChildRestoreError::Conversation);
    }
    let successor = revision
        .checked_add(1)
        .ok_or(PauseChildRestoreError::Revision)?;
    let sequence = tail
        .checked_add(1)
        .ok_or(PauseChildRestoreError::Sequence)?;
    Ok(PauseChildRestore {
        expected_revision: revision,
        revision: successor,
        sequence,
        set_ready_at: !ready_time_present,
        from: AgentStatus::Paused,
        to: AgentStatus::Ready,
    })
}

/// Rule — A cancellation transition takes the exact next revision and fixed Active status, after earlier snapshot qualification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancel_transition_result(revision, result)))]
pub fn pause_cancel_transition(revision: u64) -> Result<(u64, SandboxStatus), SandboxModelError> {
    match revision.checked_add(1) {
        Some(next) => Ok((next, SandboxStatus::Active)),
        None => Err(SandboxModelError::InvalidValue {
            field: "sandbox.revision",
        }),
    }
}

/// Rule — Prepare forward suspension from the exact live executing Pause and a representable publication time; the original runtime is retained and the next revision must fit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_suspend_transition_result(status, runtime_present, home_present, lease, holder, fence, at_seconds, revision, result)))]
pub fn pause_suspend_transition(
    status: SandboxStatus,
    runtime_present: bool,
    home_present: bool,
    lease: Option<&ActiveOpLease>,
    holder: &str,
    fence: u64,
    at_seconds: Option<u64>,
    revision: u64,
) -> Result<(u64, SandboxStatus), SandboxModelError> {
    let invalid = SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    };
    let Some(seconds) = at_seconds else {
        return Err(invalid);
    };
    if seconds > (i64::MAX / 1_000) as u64 {
        return Err(invalid);
    }
    let at_ms = (seconds as i64) * 1_000;
    let Some(lease) = lease else {
        return Err(invalid);
    };
    let observed = lease.observe();
    if !matches!(status, SandboxStatus::Pausing)
        || !runtime_present
        || !home_present
        || !matches!(observed.kind, MajorOpKind::PauseSandbox)
        || !matches!(observed.phase, OpExecPhase::Executing)
        || observed.owner != holder
        || observed.fence != fence
        || at_ms >= observed.until_ms
        || at_ms >= observed.deadline_ms
    {
        return Err(invalid);
    }
    match revision.checked_add(1) {
        Some(next) => Ok((next, SandboxStatus::Paused)),
        None => Err(SandboxModelError::InvalidValue {
            field: "sandbox.revision",
        }),
    }
}

/// The memory lifecycle write's two independent effects selected together from the same admitted row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseLifecycleRoute {
    pub park_cohort: bool,
    pub publication: PauseLifecyclePublication,
}

/// Rule — Only a numbered Active-to-Pausing change records a new cohort. A numbered completion publishes Pause or Revive, and an ordinary Pause completion keeps an already admitted cohort's custody requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_lifecycle_route_result(numbered, prior, proposed, admitted_pause, result)))]
pub fn pause_lifecycle_route(
    numbered: bool,
    prior: SandboxStatus,
    proposed: SandboxStatus,
    admitted_pause: bool,
) -> PauseLifecycleRoute {
    let park_cohort = numbered
        && matches!(prior, SandboxStatus::Active)
        && matches!(proposed, SandboxStatus::Pausing);
    let publication = forward_publication(prior, proposed);
    let publication = if numbered {
        publication
    } else {
        match publication {
            Some(ForwardPublication::Pause) if admitted_pause => Some(ForwardPublication::Pause),
            _ => None,
        }
    };
    PauseLifecycleRoute {
        park_cohort,
        publication: match publication {
            None => PauseLifecyclePublication::Ordinary,
            Some(ForwardPublication::Pause) => PauseLifecyclePublication::ConfirmPause,
            Some(ForwardPublication::Revive) => PauseLifecyclePublication::ConfirmRevive,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseLifecycleRevision {
    Missing,
    Conflict,
    Write,
}

/// A checkpoint may be advanced on the candidate before its revision guard is reported, exactly as in the existing memory transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseLifecycleWrite<C> {
    pub checkpoint: Option<C>,
    pub agent: PauseLifecycleRevision,
}

/// Rule — Preserve the exact optional checkpoint update and independently require the present Agent's exact next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_lifecycle_write_result(checkpoint, stored, expected, proposed, result)))]
pub fn pause_lifecycle_write<C>(
    checkpoint: Option<C>,
    stored: Option<u64>,
    expected: u64,
    proposed: u64,
) -> PauseLifecycleWrite<C> {
    let agent = match stored {
        None => PauseLifecycleRevision::Missing,
        Some(current) => match expected.checked_add(1) {
            Some(next) if current == expected && proposed == next => PauseLifecycleRevision::Write,
            _ => PauseLifecycleRevision::Conflict,
        },
    };
    PauseLifecycleWrite { checkpoint, agent }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseJournalRoute {
    Empty,
    ReadLength,
    Overflow,
    Append(u64),
}

/// Rule — Empty log batches do not create a journal entry. A nonempty batch requests the actual journal length and uses it only if it fits the stored sequence width.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_journal_route_result(events, length, result)))]
pub fn pause_journal_route<E>(events: &[E], length: Option<usize>) -> PauseJournalRoute {
    if events.is_empty() {
        return PauseJournalRoute::Empty;
    }
    let Some(length) = length else {
        return PauseJournalRoute::ReadLength;
    };
    if length as u128 > u64::MAX as u128 {
        PauseJournalRoute::Overflow
    } else {
        PauseJournalRoute::Append(length as u64)
    }
}

/// Rule — The memory publication transaction removes a retained Pause's authority after the candidate write but requires current custody for either selected completion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseLifecyclePublication {
    Ordinary,
    ConfirmPause,
    ConfirmRevive,
}

/// Rule — A lifecycle write begins capture work only when the stored row had no capture and the proposed row has one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_capture_start_result(before, after, result)))]
pub fn pause_capture_start(before: bool, after: bool) -> bool {
    !before && after
}

/// Rule — Both observations must be present; the exact row and authority or checkpoint and Agent are carried to the next checked step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_observed_pair_result(checkpoint, agent, result)))]
pub fn pause_observed_pair<C, A>(checkpoint: Option<C>, agent: Option<A>) -> Option<(C, A)> {
    Some((checkpoint?, agent?))
}

/// Rule — A refusal mutation can proceed only with its unchanged Agent lineage, expected revision and checkpoint; an explicit owner on this legacy path refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_refusal_guard_result(owner_present, parent, agent, expected_revision, checkpoint_matches, result)))]
pub fn pause_refusal_guard(
    owner_present: bool,
    parent: &str,
    agent: Option<(&str, u64)>,
    expected_revision: u64,
    checkpoint_matches: bool,
) -> bool {
    !owner_present
        && matches!(agent, Some((agent_parent, revision)) if agent_parent == parent && revision == expected_revision)
        && checkpoint_matches
}

/// The ordered positions of every segmented and legacy child record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PauseChildPartition {
    pub segmented: Vec<usize>,
    pub legacy: Vec<usize>,
}

// Rule — Every child is written once, segmented children first, and each format's original row order is preserved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_child_partition_result(formats@, result.segmented@, result.legacy@)))]
pub fn pause_child_partition(formats: &[bool]) -> PauseChildPartition {
    let mut segmented = Vec::new();
    let mut legacy = Vec::new();
    let mut index = 0usize;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(segmented@ =~= Seq::<usize>::empty());
        assert(legacy@ =~= Seq::<usize>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= formats.len(),
        pause_partition_prefix(formats@, index as int, segmented@, legacy@),
        decreases formats.len() - index,
    ))]
    while index < formats.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior_segmented = segmented@; }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior_legacy = legacy@; }
        if formats[index] {
            segmented.push(index);
        } else {
            legacy.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            advance_pause_partition(formats@, index, prior_segmented, segmented@, PauseJournalFormat::Segmented);
            advance_pause_partition(formats@, index, prior_legacy, legacy@, PauseJournalFormat::Legacy);
        }
        index += 1;
    }
    PauseChildPartition { segmented, legacy }
}

/// The next step of retained Pause preparation. The joined result is the observation from the existing concurrent permit and roster reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PausePreparation<R, P, A, E> {
    Refuse(E),
    ReadPermitAndRoster(R),
    Prepared { request: R, permit: P, agents: A },
}

/// Rule — The retained request must succeed before the actual permit/roster observation is consumed; preserve the exact refused error or prepared values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_prepare_plan_result(request, joined, result)))]
pub fn pause_prepare_plan<R, P, A, E>(
    request: Result<R, E>,
    joined: Option<Result<(P, A), E>>,
) -> PausePreparation<R, P, A, E> {
    let request = match request {
        Ok(request) => request,
        Err(error) => return PausePreparation::Refuse(error),
    };
    match joined {
        None => PausePreparation::ReadPermitAndRoster(request),
        Some(Err(error)) => PausePreparation::Refuse(error),
        Some(Ok((permit, agents))) => PausePreparation::Prepared {
            request,
            permit,
            agents,
        },
    }
}

/// Rule — A retained Home's validation precedes the parsed publication time; only a valid observation of both stages can restore the original Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_stage_ready_result(home_valid, at_seconds, result)))]
pub fn pause_stage_ready(home_valid: bool, at_seconds: Option<u64>) -> bool {
    home_valid && at_seconds.is_some()
}
