//! Choose how a worker takes, keeps and proves the custody of one admitted Sandbox operation.

use crate::fenced_timeout::{Confirmed, PhaseBError};
use crate::receiver::TakeoverTarget;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    placement::WorkScope,
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_claim_rules_spec.rs");

/// Rule — A Sandbox operation is read only for a candidate that names its own Sandbox and that the scanned placement accepts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_admitted_result(scope, id, sandbox, revision, shard, canonical, result)))]
pub fn candidate_admitted(
    scope: &WorkScope<'_>,
    id: &str,
    sandbox: &str,
    revision: u64,
    shard: u16,
    canonical: u16,
) -> bool {
    id == sandbox && scope.accepts_placement(revision, shard, canonical)
}

/// Rule — A worker claims only the expected operation, never a retirement, and only a kind it can execute.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures incumbent_claimable_result(expected, operation, kind, supported, result)))]
pub fn incumbent_claimable(
    expected: Option<&str>,
    operation: &str,
    kind: MajorOpKind,
    supported: bool,
) -> bool {
    if let Some(expected) = expected {
        if expected != operation {
            return false;
        }
    }
    supported && !matches!(kind, MajorOpKind::RetireSandbox)
}

/// Rule — An applied write and its confirmed replay carry their value. A stale fence and a superseded operation carry none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_value_result(observed, result)))]
pub fn confirmed_value<T>(observed: Confirmed<T>) -> Option<T> {
    match observed {
        Confirmed::Applied(value) | Confirmed::Replayed(value) => Some(value),
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

/// The store's answer to the renewal of an owned operation lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseRenewal<T> {
    Renewed(T),
    AtDeadline,
    Mismatch,
}

/// The claim a worker holds after a renewal, and whether the lease moved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldClaim<T> {
    pub claim: T,
    pub renewed: bool,
}

/// Rule — A renewed lease replaces the claim. A lease at its deadline keeps the incumbent. Another owner ends the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_claim_result(renewal, incumbent, result)))]
pub fn renewed_claim<T>(renewal: LeaseRenewal<T>, incumbent: T) -> Option<HeldClaim<T>> {
    match renewal {
        LeaseRenewal::Renewed(claim) => Some(HeldClaim {
            claim,
            renewed: true,
        }),
        LeaseRenewal::AtDeadline => Some(HeldClaim {
            claim: incumbent,
            renewed: false,
        }),
        LeaseRenewal::Mismatch => None,
    }
}

/// The use of an attempt to prove a stopped source.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoppedSource<P> {
    Observed(P),
    Yield,
    RuntimeUnverified,
    Unqualified,
}

/// Rule — Lost custody and a later retry yield the claim. An unverified runtime keeps its own error. A fatal answer and an expired credential leave the evidence unqualified.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_source_result(observed, result)))]
pub fn stopped_source<P, Delay, Wake>(
    observed: Result<P, PhaseBError<Delay, Wake>>,
) -> StoppedSource<P> {
    match observed {
        Ok(proof) => StoppedSource::Observed(proof),
        Err(
            PhaseBError::CustodyLost
            | PhaseBError::RetryAfter(_)
            | PhaseBError::RetryNativeHomeAt { .. },
        ) => StoppedSource::Yield,
        Err(PhaseBError::RetainedRuntimeUnverified) => StoppedSource::RuntimeUnverified,
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => StoppedSource::Unqualified,
    }
}

/// Rule — An unpublished image target is looked up only when no provider replay was recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unpublished_target_read_result(replayed, result)))]
pub fn unpublished_target_read(replayed: bool) -> bool {
    !replayed
}

/// Rule — The stopped source is proved inside the provider window, and never for an unpublished target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_source_window_result(until, unpublished, result)))]
pub fn stopped_source_window<T>(until: Option<T>, unpublished: bool) -> Option<T> {
    if unpublished {
        None
    } else {
        until
    }
}

/// Rule — Before a receiver challenge the placement must still be the scanned revision and accept the candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_still_placed_result(current, scanned, revision, shard, canonical, result)))]
pub fn candidate_still_placed(
    current: Option<&WorkScope<'_>>,
    scanned: u64,
    revision: u64,
    shard: u16,
    canonical: u16,
) -> bool {
    match current {
        Some(scope) => {
            scope.placement_revision == scanned
                && scope.accepts_placement(revision, shard, canonical)
        }
        None => false,
    }
}

/// Rule — A renewed lease or a later placement deadline requires a new read of the committed operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_reread_result(renewed, placement_extension_ns, result)))]
pub fn claim_reread(renewed: bool, placement_extension_ns: u128) -> bool {
    renewed || placement_extension_ns > 0
}

/// Rule — Only an executing Pause names its confirmed receiver, and only an executing Create without a receiver names its undispatched allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_witness_result(kind, phase, bound, result)))]
pub fn entry_witness(kind: MajorOpKind, phase: OpExecPhase, bound: bool) -> Option<&'static str> {
    if !matches!(phase, OpExecPhase::Executing) {
        return None;
    }
    if !bound {
        return Some("undispatched_create_confirmed");
    }
    if matches!(kind, MajorOpKind::PauseSandbox) {
        Some("custody_confirmed")
    } else {
        None
    }
}

/// Rule — The end of a placement names an absent placement first, then a shard of another member, then the passed deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_end_result(holds_shard, result)))]
pub fn placement_end(holds_shard: Option<bool>) -> &'static str {
    match holds_shard {
        None => "placement expired or withdrawn",
        Some(held) => {
            if held {
                "placement deadline passed or its watch closed"
            } else {
                "shard left the lease member"
            }
        }
    }
}

/// The runtime transition whose launch permit a claim can replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayedTransition {
    Suspend,
    Resume,
}

/// Rule — A recorded launch permit is replayed only for its own transition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replayed_permit_result(recorded, wanted, result)))]
pub fn replayed_permit<P>(
    recorded: Option<(ReplayedTransition, P)>,
    wanted: ReplayedTransition,
) -> Option<P> {
    match (recorded, wanted) {
        (Some((ReplayedTransition::Suspend, permit)), ReplayedTransition::Suspend)
        | (Some((ReplayedTransition::Resume, permit)), ReplayedTransition::Resume) => Some(permit),
        _ => None,
    }
}

/// Rule — The grant of an operation is read only for a Sandbox operation with an established epoch, held by the member of the scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_custody_entry_result(sandbox_resource, epoch, owner, member, result)))]
pub fn operation_custody_entry(
    sandbox_resource: bool,
    epoch: u64,
    owner: &str,
    member: &str,
) -> bool {
    sandbox_resource && epoch != 0 && owner == member
}

/// The exact receiver, member and fence of one grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrantPin<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub member: &'a str,
    pub epoch: u64,
    pub write_fence: u64,
}

/// Rule — A grant is proved again only with the same receiver, member, epoch and write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_kept_result(pinned, current, result)))]
pub fn grant_kept(pinned: GrantPin<'_>, current: GrantPin<'_>) -> bool {
    pinned.handle == current.handle
        && pinned.sandbox == current.sandbox
        && pinned.generation == current.generation
        && pinned.boot == current.boot
        && pinned.home == current.home
        && pinned.member == current.member
        && active_grant_kept(
            pinned.epoch,
            pinned.write_fence,
            current.epoch,
            current.write_fence,
        )
}

/// Rule — An Active grant continues only at its own epoch and write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_grant_kept_result(epoch, write_fence, current_epoch, current_write_fence, result)))]
pub fn active_grant_kept(
    epoch: u64,
    write_fence: u64,
    current_epoch: u64,
    current_write_fence: u64,
) -> bool {
    epoch == current_epoch && write_fence == current_write_fence
}

/// How a grant is proved again in the store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantRead {
    ObserveOperation,
    RenewActive,
    ReadActive,
}

/// Rule — An executing operation renews its own lease, so its grant is only observed. An Active grant is extended by a renewal and read by a confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_read_result(active, renew, result)))]
pub fn grant_read(active: bool, renew: bool) -> GrantRead {
    if !active {
        GrantRead::ObserveOperation
    } else if renew {
        GrantRead::RenewActive
    } else {
        GrantRead::ReadActive
    }
}

/// Rule — Only a cold Create without a Claim and without a controller can be undispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures undispatched_create_source_result(kind, target, result)))]
pub fn undispatched_create_source(kind: MajorOpKind, target: TakeoverTarget) -> bool {
    match target {
        TakeoverTarget::Allocation {
            claim_present,
            controller_present,
        } => matches!(kind, MajorOpKind::ProvisionSandbox) && !claim_present && !controller_present,
        TakeoverTarget::RetainedRuntime | TakeoverTarget::AgentSlot => false,
    }
}

/// The durable proof that a cold Create was not dispatched.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndispatchedCreateRead {
    Unbound,
    Rollback,
}

/// Rule — An executing Create proves its unbound allocation. A rollback proves that nothing was dispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures undispatched_create_read_result(phase, result)))]
pub fn undispatched_create_read(phase: OpExecPhase) -> UndispatchedCreateRead {
    match phase {
        OpExecPhase::Executing => UndispatchedCreateRead::Unbound,
        OpExecPhase::FencingRollback => UndispatchedCreateRead::Rollback,
    }
}

/// The custody under which a parent Sandbox can lend its receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverParent {
    Active,
    Creating,
    NoReceiver,
}

/// Rule — An Active Sandbox lends its own receiver, a Provisioning one the receiver of its Create. No other status lends one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_parent_result(status, result)))]
pub fn receiver_parent(status: SandboxStatus) -> ReceiverParent {
    match status {
        SandboxStatus::Active => ReceiverParent::Active,
        SandboxStatus::Provisioning => ReceiverParent::Creating,
        _ => ReceiverParent::NoReceiver,
    }
}

/// Rule — A created receiver must carry the admitted generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures created_generation_result(recorded, admitted, result)))]
pub fn created_generation(recorded: Option<u64>, admitted: u64) -> bool {
    match recorded {
        Some(recorded) => recorded == admitted,
        None => false,
    }
}

/// Rule — A cold native receiver must carry the admitted generation, a valid boot and the handle of its bound Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_native_binding_result(recorded, admitted, valid_boot, runtime, bound, result)))]
pub fn cold_native_binding(
    recorded: Option<u64>,
    admitted: u64,
    valid_boot: bool,
    runtime: &str,
    bound: &str,
) -> bool {
    created_generation(recorded, admitted) && valid_boot && runtime == bound
}

/// The evidence for the Home of an allocated receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeEvidence {
    Unclaimed,
    CompareClaim,
    Refuse,
}

/// Rule — A Home without a Claim needs no native authority and no pool. A Claim needs its native authority to compare. Every other pair is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_evidence_result(claim, authority, pool, result)))]
pub fn home_evidence(claim: bool, authority: bool, pool: bool) -> HomeEvidence {
    if claim && authority {
        HomeEvidence::CompareClaim
    } else if !claim && !authority && !pool {
        HomeEvidence::Unclaimed
    } else {
        HomeEvidence::Refuse
    }
}

/// Rule — A retained runtime lends its receiver only to a Sandbox operation, and only with a recorded handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_receiver_result(sandbox_resource, runtime, result)))]
pub fn retained_receiver(sandbox_resource: bool, runtime: &str) -> bool {
    sandbox_resource && !runtime.is_empty()
}

/// The row that names the receiver of a cold Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdCreateEvidence<P> {
    BoundNative(P),
    AllocatedRow,
}

/// Rule — A bound native attachment names the receiver of a cold Create. Without one the allocated row does.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_create_evidence_result(parent, result)))]
pub fn cold_create_evidence<P>(parent: Option<P>) -> ColdCreateEvidence<P> {
    match parent {
        Some(parent) => ColdCreateEvidence::BoundNative(parent),
        None => ColdCreateEvidence::AllocatedRow,
    }
}

/// Rule — A renewal starts only under a placement that still holds the Sandbox. An absent placement and a changed one keep their own reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_placement_result(placed, result)))]
pub fn renewal_placement(placed: Option<bool>) -> Result<(), &'static str> {
    match placed {
        None => Err("its placement is unavailable"),
        Some(placed) => {
            if placed {
                Ok(())
            } else {
                Err("its placement changed")
            }
        }
    }
}

/// The answer of one receiver renewal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewalAnswer<T, E> {
    Continue(T),
    PlacementChanged,
    NotProved,
    Unavailable(E),
}

/// Rule — A proved renewal counts only while the placement still holds. A missing grant and a store error keep their own reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_answer_result(renewed, placed, result)))]
pub fn renewal_answer<T, E>(renewed: Result<Option<T>, E>, placed: bool) -> RenewalAnswer<T, E> {
    match renewed {
        Ok(Some(until)) => {
            if placed {
                RenewalAnswer::Continue(until)
            } else {
                RenewalAnswer::PlacementChanged
            }
        }
        Ok(None) => RenewalAnswer::NotProved,
        Err(error) => RenewalAnswer::Unavailable(error),
    }
}

/// The next step of a send after one renewal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewedSend<T> {
    End,
    ReturnReply,
    Wait(T),
}

/// Rule — A lost grant ends the send and discards a held reply. A proved one releases the held reply or continues the wait.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_send_result(renewed, reply_held, result)))]
pub fn renewed_send<T>(renewed: Option<T>, reply_held: bool) -> RenewedSend<T> {
    match renewed {
        None => RenewedSend::End,
        Some(until) => {
            if reply_held {
                RenewedSend::ReturnReply
            } else {
                RenewedSend::Wait(until)
            }
        }
    }
}

/// Rule — A reply that arrives during a renewal waits for the proof of that renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reply_waits_result(renewal_in_flight, result)))]
pub fn reply_waits(renewal_in_flight: bool) -> bool {
    renewal_in_flight
}

/// Rule — A renewal never shortens the deadline that was already acknowledged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures later_deadline_result(previous, renewed, extension_ns, result)))]
pub fn later_deadline<T>(previous: T, renewed: T, extension_ns: u128) -> T {
    if extension_ns > 0 {
        renewed
    } else {
        previous
    }
}

/// Rule — A receiver is used only until its limit. The earlier of both times ends the grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures earlier_deadline_result(until, limit, excess_ns, result)))]
pub fn earlier_deadline<T>(until: T, limit: T, excess_ns: u128) -> T {
    if excess_ns > 0 {
        limit
    } else {
        until
    }
}

/// Rule — A Create that was not dispatched has no receiver to lend.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures created_receiver_lent_result(undispatched, result)))]
pub fn created_receiver_lent(undispatched: bool) -> bool {
    !undispatched
}
