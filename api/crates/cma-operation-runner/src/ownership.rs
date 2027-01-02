//! Admission and renewal decisions for an exact Agent owner.

use cma_sandbox_contract::owner_protocol::ReceiverConfirmationCustody;
use cma_sandbox_domain::lease::{ActiveOpLease, OpExecPhase};
use cma_sandbox_domain::ownership::{Member, Membership, OwnershipError, PROTOCOL_VERSION};
use cma_types::{AgentId, SandboxId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_spec.rs");

// Rule — A sampled lease stays live exactly while its signed remaining span is positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_span_live_result(remaining_ns, result)))]
pub fn lease_span_is_live(remaining_ns: i128) -> bool {
    remaining_ns > 0
}

// Rule — Only a surplus above the requested minimum qualifies a lease span for reuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_span_minimum_result(remaining_ns, minimum_ns, result)))]
pub fn lease_span_exceeds_minimum(remaining_ns: u128, minimum_ns: u128) -> bool {
    remaining_ns > minimum_ns
}

// Rule — Express the exact difference between two sampled durations without truncating seconds or fractional nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_duration_difference_ns_result(ahead, behind, result)))]
pub fn signed_duration_difference_ns(ahead: (u64, u32), behind: (u64, u32)) -> i128 {
    let ahead_ns = (ahead.0 as i128) * 1_000_000_000 + (ahead.1 as i128);
    let behind_ns = (behind.0 as i128) * 1_000_000_000 + (behind.1 as i128);
    ahead_ns - behind_ns
}

/// Rule — Return the exact completed work only while the sampled authority
/// has a live deadline. Otherwise report stale ownership.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_work_completion_result(deadline, output, result)))]
pub fn complete_local_work<Deadline, Output>(
    deadline: Option<Deadline>,
    output: Output,
) -> Result<Output, OwnershipError> {
    match deadline {
        Some(_) => Ok(output),
        None => Err(OwnershipError::Stale),
    }
}

/// The next active-work count, conditional on the live authority sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalWorkAdmission {
    Refuse,
    Admit(usize),
    Overflow,
}

/// Rule — Refuse stale authority before changing the count. Live authority adds one guard, with an explicit overflow result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_work_admission_result(live, count, result)))]
pub fn local_work_admission(live: bool, count: usize) -> LocalWorkAdmission {
    if !live {
        return LocalWorkAdmission::Refuse;
    }
    match count.checked_add(1) {
        Some(next) => LocalWorkAdmission::Admit(next),
        None => LocalWorkAdmission::Overflow,
    }
}

/// Rule — Dropping a guard removes exactly one from a positive count. Zero has no predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_work_release_result(count, result)))]
pub fn local_work_release(count: usize) -> Option<usize> {
    count.checked_sub(1)
}

/// Select whether a receiver retry can record the initial handshake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetryEvidenceAction<Evidence> {
    Reuse(Evidence),
    Install,
    Refuse,
}

/// Rule — Reuse the exact retained evidence even after registration. Without
/// existing evidence, only an empty receiver registry can start recording.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retry_evidence_action_result(retained, registered, action)))]
pub fn retry_evidence_action<Evidence>(
    retained: Option<Evidence>,
    registered: usize,
) -> RetryEvidenceAction<Evidence> {
    match retained {
        Some(evidence) => RetryEvidenceAction::Reuse(evidence),
        None if registered == 0 => RetryEvidenceAction::Install,
        None => RetryEvidenceAction::Refuse,
    }
}

/// Identity carried by an admitted owner and by a renewed lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerIdentity<'a> {
    pub agent_id: &'a str,
    pub instance_id: &'a str,
    pub epoch: u64,
    pub protocol: u32,
}

// Rule — A renewal refers to the admitted owner only when all four identity fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_identity_result(admitted, received, result)))]
pub fn same_owner(admitted: OwnerIdentity<'_>, received: OwnerIdentity<'_>) -> bool {
    admitted.agent_id == received.agent_id
        && admitted.instance_id == received.instance_id
        && admitted.epoch == received.epoch
        && admitted.protocol == received.protocol
}

/// The two durable identifiers in an Agent placement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AcquisitionPlacement<'a> {
    pub agent: &'a AgentId,
    pub sandbox: &'a SandboxId,
}

/// A scoped acquisition may reuse only the same captured Agent and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_placement_result(requested, captured, result)))]
pub fn acquisition_placement_matches(
    requested: AcquisitionPlacement<'_>,
    captured: Option<AcquisitionPlacement<'_>>,
) -> bool {
    match captured {
        Some(captured) => {
            requested.agent.as_str() == captured.agent.as_str()
                && requested.sandbox.as_str() == captured.sandbox.as_str()
        }
        None => false,
    }
}

/// A late grant is confirmed only by the same owner with at least the original expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures late_acquisition_readback_result(granted, readback, result)))]
pub fn late_acquisition_readback_matches(
    granted: (OwnerIdentity<'_>, i64),
    readback: Option<(OwnerIdentity<'_>, i64)>,
) -> bool {
    match readback {
        Some((owner, expires_at_ms)) => {
            same_owner(granted.0, owner) && expires_at_ms >= granted.1
        }
        None => false,
    }
}

/// Validation result for the acknowledged store write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalReceipt {
    WrongOwner,
    InvalidDeadline,
    Accepted,
}

// Rule — A different owner is refused first. The admitted owner needs a positive absolute expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_receipt_result(admitted, received, expires_at_ms, result)))]
pub fn renewal_receipt(
    admitted: OwnerIdentity<'_>,
    received: OwnerIdentity<'_>,
    expires_at_ms: i64,
) -> RenewalReceipt {
    if !same_owner(admitted, received) {
        RenewalReceipt::WrongOwner
    } else if expires_at_ms <= 0 {
        RenewalReceipt::InvalidDeadline
    } else {
        RenewalReceipt::Accepted
    }
}

/// Which write to retain under the renewal slot lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalAdmission {
    Refuse,
    Start,
    Reuse,
    Replace,
}

/// A retained write is `Some(true)` only after its exact renewal receipt is validated.
// Rule — Only current authority admits a write. A valid completed renewal can be replaced. Any other retained write must be reused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_admission_result(current, retained, result)))]
pub fn renewal_admission(current: bool, retained: Option<bool>) -> RenewalAdmission {
    match (current, retained) {
        (false, _) => RenewalAdmission::Refuse,
        (true, None) => RenewalAdmission::Start,
        (true, Some(false)) => RenewalAdmission::Reuse,
        (true, Some(true)) => RenewalAdmission::Replace,
    }
}

// Rule — A store expiry must leave a positive lifetime expressible in the existing signed millisecond range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_lifetime_result(sample_ms, expires_ms, result)))]
pub fn renewal_lifetime_ms(sample_ms: i64, expires_ms: i64) -> Option<u64> {
    let delta = i128::from(expires_ms) - i128::from(sample_ms);
    if delta > 0 && delta <= i128::from(i64::MAX) {
        Some(delta as u64)
    } else {
        None
    }
}

/// Rule — Use the first live, non-draining row on the active protocol for the requested member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures serving_member_expiry_result(sample, instance_id, result)))]
pub fn select_serving_member(sample: &Membership, instance_id: &str) -> Option<i64> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sample.members@.len(),
            forall |i: int| 0 <= i < index ==>
                !serving_member(#[trigger] sample.members@[i], instance_id, sample.now_ms),
        decreases sample.members@.len() - index,
    ))]
    while index < sample.members.len() {
        let member = &sample.members[index];
        if member.instance_id.as_str() == instance_id
            && !member.draining
            && member.protocol == PROTOCOL_VERSION
            && member.is_live(sample.now_ms)
        {
            return Some(member.expires_at_ms);
        }
        index += 1;
    }
    None
}

/// Rule — Return the shorter positive lifetime only for the exact owner and a representable span.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_owner_lifetime_result(expected, observed, now, member_until, owner_until, result)))]
pub fn live_owner_lifetime(
    expected: OwnerIdentity<'_>,
    observed: OwnerIdentity<'_>,
    now: i64,
    member_until: i64,
    owner_until: i64,
) -> Option<u64> {
    if !same_owner(expected, observed) {
        return None;
    }
    let expires = if member_until <= owner_until { member_until } else { owner_until };
    renewal_lifetime_ms(now, expires)
}

/// Local action after observing the previous lease at the sampled time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalRenewal<Deadline> {
    Preserve,
    Revoke,
    SetDeadline(Deadline),
}

/// The exact deadline paired with its signed nanosecond offset from the clock sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampledDeadline<Deadline> {
    pub deadline: Deadline,
    pub remaining_ns: i128,
}

// Rule — Preserve closed custody. A live owner takes the proposed deadline only while it is strictly later than the clock sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_renewal_result(live, proposed, result)))]
pub fn local_renewal<Deadline>(
    live: bool,
    proposed: SampledDeadline<Deadline>,
) -> LocalRenewal<Deadline> {
    if !live {
        LocalRenewal::Preserve
    } else if proposed.remaining_ns > 0 {
        LocalRenewal::SetDeadline(proposed.deadline)
    } else {
        LocalRenewal::Revoke
    }
}

/// A checkpoint can repeat the current token while there is room in its capture.
// Rule — A full capture or a different token for the same Agent refuses the observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_admission_result(previous, received, count, limit, result)))]
pub fn admits_transport_observation(
    previous: Option<OwnerIdentity<'_>>,
    received: OwnerIdentity<'_>,
    count: usize,
    limit: usize,
) -> bool {
    let compatible = match previous {
        Some(owner) => same_owner(owner, received),
        None => true,
    };
    compatible && count < limit
}

// Rule — Missing observation scope admits the no-op. A present scope preserves the exact observation result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transport_observation_scope_result(observed, result)))]
pub fn transport_observation_result<E>(observed: Option<Result<(), E>>) -> Result<(), E> {
    match observed {
        None => Ok(()),
        Some(result) => result,
    }
}

// Rule — An acquired token names the requested Agent, the acquiring member, the expected protocol and a positive epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_identity_result(agent_id, instance_id, protocol, received, result)))]
pub fn acquisition_identity_matches(
    agent_id: &str,
    instance_id: &str,
    protocol: u32,
    received: OwnerIdentity<'_>,
) -> bool {
    received.agent_id == agent_id
        && received.instance_id == instance_id
        && received.protocol == protocol
        && received.epoch > 0
}

/// Membership and owner observations taken during the final renewal check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalMemberState {
    Unavailable,
    Draining {
        planned_legacy_stop: bool,
        obsolete: bool,
    },
    Serving {
        obsolete: bool,
    },
}

/// Admission to a renewal under the originally sampled owner deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerRenewalGate<Deadline> {
    Refuse,
    Skip,
    Proceed(Deadline),
}

// Rule — Membership failure refuses. A planned legacy drain may skip a live or obsolete owner. A serving member skips obsolete owners and otherwise needs a live sampled deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_renewal_gate_result(member, deadline, result)))]
pub fn owner_renewal_gate<Deadline>(
    member: RenewalMemberState,
    deadline: Option<Deadline>,
) -> OwnerRenewalGate<Deadline> {
    match member {
        RenewalMemberState::Unavailable => OwnerRenewalGate::Refuse,
        RenewalMemberState::Draining {
            planned_legacy_stop,
            obsolete,
        } => {
            if planned_legacy_stop && (deadline.is_some() || obsolete) {
                OwnerRenewalGate::Skip
            } else {
                OwnerRenewalGate::Refuse
            }
        }
        RenewalMemberState::Serving { obsolete: true } => OwnerRenewalGate::Skip,
        RenewalMemberState::Serving { obsolete: false } => match deadline {
            Some(until) => OwnerRenewalGate::Proceed(until),
            None => OwnerRenewalGate::Refuse,
        },
    }
}

/// How an acquired epoch affects the retained coordinator slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcquiredCustody {
    KeepRetained,
    RemoveSuperseded,
    Continue,
}

// Rule — Only a strictly newer acquisition can replace retained custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures newer_acquisition_result(acquired, retained, result)))]
pub fn acquisition_is_newer(acquired: u64, retained: u64) -> bool {
    acquired > retained
}

// Rule — Keep an equal or newer retained epoch first. Otherwise remove a slot only when the receiver has settled a strictly newer epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquired_custody_result(acquired, retained, receiver_epoch, result)))]
pub fn acquired_custody(
    acquired: u64,
    retained: Option<u64>,
    receiver_epoch: Option<u64>,
) -> AcquiredCustody {
    if let Some(epoch) = retained {
        if !acquisition_is_newer(acquired, epoch) {
            return AcquiredCustody::KeepRetained;
        }
    }
    if let Some(epoch) = receiver_epoch {
        if acquisition_is_newer(epoch, acquired) {
            return AcquiredCustody::RemoveSuperseded;
        }
    }
    AcquiredCustody::Continue
}

/// Observations collected in order under the member-deadline lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcquisitionPublicationObservations {
    pub allowed: bool,
    pub owner_remaining_ns: Option<i128>,
    pub member_remaining_ns: Option<i128>,
    pub draining: Option<bool>,
    pub failed: Option<bool>,
    pub dependency_held: Option<bool>,
    pub skipped_heartbeats: Option<u32>,
}

/// The first missing fact that prevents acquired custody from serving.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcquisitionRefusal {
    UnconfirmedDeadline,
    PublicationDisabled,
    OwnerExpired,
    MemberExpired,
    Draining,
    CoordinatorFailed,
    DependencyHeld,
    HeartbeatSkipped,
}

/// Request one live sample, publish the exact deadline, or refuse at the first failed gate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AcquisitionPublication<Deadline> {
    SampleOwner(Deadline),
    SampleMember,
    SampleDraining,
    SampleFailure,
    SampleDependency,
    SampleHeartbeats,
    Publish(Deadline),
    Refuse(AcquisitionRefusal),
}

// Rule — Request the first unobserved fact, refuse at the first failed gate, or publish the original deadline after every gate passes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_acquisition_publication_result(deadline, facts, result)))]
pub fn next_acquisition_publication<Deadline>(
    deadline: Option<Deadline>,
    facts: AcquisitionPublicationObservations,
) -> AcquisitionPublication<Deadline> {
    use AcquisitionPublication::*;
    use AcquisitionRefusal::*;

    let Some(until) = deadline else {
        return Refuse(UnconfirmedDeadline);
    };
    if !facts.allowed {
        return Refuse(PublicationDisabled);
    }
    let Some(owner_remaining) = facts.owner_remaining_ns else {
        return SampleOwner(until);
    };
    if !lease_span_is_live(owner_remaining) {
        return Refuse(OwnerExpired);
    }
    let Some(member_remaining) = facts.member_remaining_ns else {
        return SampleMember;
    };
    if !lease_span_is_live(member_remaining) {
        return Refuse(MemberExpired);
    }
    match facts.draining {
        None => return SampleDraining,
        Some(true) => return Refuse(Draining),
        Some(false) => (),
    }
    match facts.failed {
        None => return SampleFailure,
        Some(true) => return Refuse(CoordinatorFailed),
        Some(false) => (),
    }
    match facts.dependency_held {
        None => return SampleDependency,
        Some(true) => return Refuse(DependencyHeld),
        Some(false) => (),
    }
    match facts.skipped_heartbeats {
        None => SampleHeartbeats,
        Some(0) => Publish(until),
        Some(_) => Refuse(HeartbeatSkipped),
    }
}

/// Observations collected in order under the member-deadline lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcquisitionPublicationFacts {
    pub allowed: bool,
    pub member_remaining_ns: Option<i128>,
    pub serving: bool,
    pub coordinator_healthy: bool,
    pub dependency_ready: bool,
    pub skipped_heartbeats: u32,
}

// Rule — Publish the original confirmed deadline only when every gate passes. A refusal names the first missing fact in the coordinator's publication order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_publication_result(deadline, facts, result)))]
pub fn acquisition_publication<Deadline>(
    deadline: Option<SampledDeadline<Deadline>>,
    facts: AcquisitionPublicationFacts,
) -> Result<Deadline, AcquisitionRefusal> {
    let (confirmed, owner_remaining) = match deadline {
        Some(sample) => (Some(sample.deadline), sample.remaining_ns),
        None => (None, 0),
    };
    let member_remaining = match facts.member_remaining_ns {
        Some(remaining) => remaining,
        None => 0,
    };
    let observations = AcquisitionPublicationObservations {
        allowed: facts.allowed,
        owner_remaining_ns: Some(owner_remaining),
        member_remaining_ns: Some(member_remaining),
        draining: Some(!facts.serving),
        failed: Some(!facts.coordinator_healthy),
        dependency_held: Some(!facts.dependency_ready),
        skipped_heartbeats: Some(facts.skipped_heartbeats),
    };
    match next_acquisition_publication(confirmed, observations) {
        AcquisitionPublication::Publish(until) => Ok(until),
        AcquisitionPublication::Refuse(reason) => Err(reason),
        _ => Err(AcquisitionRefusal::UnconfirmedDeadline),
    }
}

/// A cancelled legacy owner can be forgotten only after observing a newer stored epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_cancelled_successor_result(retained, observed, result)))]
pub fn legacy_cancelled_successor(retained: u64, observed: Option<u64>) -> Option<u64> {
    match observed {
        Some(epoch) if acquisition_is_newer(epoch, retained) => Some(epoch),
        _ => None,
    }
}

/// Unconfirmed legacy retirement retains the exact owner while its token is still stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_unconfirmed_may_forget_result(retained, observed, result)))]
pub fn legacy_unconfirmed_may_forget(
    retained: OwnerIdentity<'_>,
    observed: Option<OwnerIdentity<'_>>,
) -> bool {
    match observed {
        Some(owner) => !same_owner(retained, owner),
        None => true,
    }
}

/// Evidence of a durable successor during retirement of a retained owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuccessorObservation {
    Retain,
    Invalid,
    Superseded(u64),
}

// Rule — Missing or equal-or-older valid custody retains the old owner. A present invalid record refuses before checking replacement. An exact valid successor supplies its strictly newer epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures successor_observation_result(agent_id, retained_epoch, protocol, observed, result)))]
pub fn successor_observation(
    agent_id: &str,
    retained_epoch: u64,
    protocol: u32,
    observed: Option<(OwnerIdentity<'_>, i64)>,
) -> SuccessorObservation {
    let Some((owner, expires_at_ms)) = observed else {
        return SuccessorObservation::Retain;
    };
    if owner.agent_id != agent_id
        || owner.instance_id.is_empty()
        || owner.protocol != protocol
        || owner.epoch == 0
        || expires_at_ms <= 0
    {
        SuccessorObservation::Invalid
    } else if acquisition_is_newer(owner.epoch, retained_epoch) {
        SuccessorObservation::Superseded(owner.epoch)
    } else {
        SuccessorObservation::Retain
    }
}

/// Borrow the original registration, including the entire stored lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LifecycleClaimFrame<'a> {
    pub resource: LifecycleResource,
    pub resource_id: &'a str,
    pub status: &'a str,
    pub lease: &'a ActiveOpLease,
}

/// Collection owning a lifecycle operation lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LifecycleResource {
    Sandbox,
    Workspace,
    Agent,
    Outbox,
}

// Rule — Frame equality retains the resource, status, exact stored lease identity and exact expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_claim_equal_result(prior, received, result)))]
pub fn same_lifecycle_claim(
    prior: LifecycleClaimFrame<'_>,
    received: LifecycleClaimFrame<'_>,
) -> bool {
    let prior_expiry = prior.lease.observe().until_ms;
    let received_expiry = received.lease.observe().until_ms;
    prior.resource as u8 == received.resource as u8
        && prior.resource_id == received.resource_id
        && prior.status == received.status
        && prior_expiry == received_expiry
        && received.lease.renews(prior.lease)
}

/// Action for a new claim when a live watch already exists for the resource.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleWatchAction {
    Reuse,
    Refuse,
    Replace,
}

// Rule — Reuse an exact current claim with no fence regression. Replace for a newer fence or an exact same-fence transition to rollback. Refuse all other claims.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_watch_action_result(retained, current, next, result)))]
pub fn lifecycle_watch_action(
    retained: LifecycleClaimFrame<'_>,
    current: Option<LifecycleClaimFrame<'_>>,
    next: LifecycleClaimFrame<'_>,
) -> LifecycleWatchAction {
    let retained_fence = retained.lease.observe().fence;
    let next_fence = next.lease.observe().fence;
    if next_fence < retained_fence {
        return LifecycleWatchAction::Refuse;
    }
    match current {
        Some(current) if same_lifecycle_claim(current, next) => return LifecycleWatchAction::Reuse,
        _ => {}
    }
    if next_fence > retained_fence
        || (next.resource as u8 == retained.resource as u8
            && next.resource_id == retained.resource_id
            && next.status == retained.status
            && next.lease.confirms_rollback_of(retained.lease))
    {
        LifecycleWatchAction::Replace
    } else {
        LifecycleWatchAction::Refuse
    }
}

/// Decide whether to include a tracked lease in the next store renewal.
/// Rule — Skip only a lease whose observed signed, saturated remaining lifetime is strictly above the threshold and at most the fresh-lease bound. Missing observations renew.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_renewal_due_result(now_ms, threshold_ms, expiry_ms, fresh_bound_ms, result)))]
pub fn lifecycle_renewal_due(
    now_ms: Option<i64>,
    threshold_ms: Option<i64>,
    expiry_ms: i64,
    fresh_bound_ms: i64,
) -> bool {
    match (now_ms, threshold_ms) {
        (Some(now), Some(threshold)) => {
            let remaining =
                crate::fenced_timeout::saturate_timestamp(i128::from(expiry_ms) - i128::from(now));
            remaining <= threshold || remaining > fresh_bound_ms
        }
        _ => true,
    }
}

// Rule — Confirm one unique reply for the complete submitted frame. Only expiry may advance, by at most one lease step, and executing custody remains within the admitted deadline plus that step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_confirmation_result(submitted, received, duplicate, maximum_step_ms, result)))]
pub fn lifecycle_confirmation_valid(
    submitted: LifecycleClaimFrame<'_>,
    received: LifecycleClaimFrame<'_>,
    duplicate: bool,
    maximum_step_ms: u64,
) -> bool {
    if duplicate
        || submitted.resource as u8 != received.resource as u8
        || submitted.resource_id != received.resource_id
        || submitted.status != received.status
        || !received.lease.renews(submitted.lease)
    {
        return false;
    }
    let admitted = submitted.lease.observe();
    let previous = i128::from(admitted.until_ms);
    let renewed = i128::from(received.lease.observe().until_ms);
    let deadline = i128::from(admitted.deadline_ms);
    let step = i128::from(maximum_step_ms);
    renewed <= previous + step
        && (renewed == previous
            || !matches!(admitted.phase, OpExecPhase::Executing)
            || renewed <= deadline + step)
}

/// Why the coordinator is reading back the current Agent lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchReadbackMode {
    ObserveOnly,
    ConfirmUnacknowledgedWrite,
    RetryPartialBatch,
}

/// Whether the store confirmed the original owner and its existing authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchReadbackEvidence<Deadline> {
    Missing,
    OwnerObsolete,
    OwnerLive {
        deadline: Deadline,
        remaining_ns: i128,
        observed_remaining_ns: i128,
    },
}

/// How the coordinator should settle or retry this Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchReadbackAction<Deadline> {
    Preserve,
    Contain,
    Retry(Deadline),
}

/// Rule — Missing evidence contains the owner. A confirmed live owner is retried only after a partial batch, under its original deadline. An ambiguous write can preserve a live grant only if readback covers its remaining deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_readback_result(mode, evidence, result)))]
pub fn batch_readback_action<Deadline>(
    mode: BatchReadbackMode,
    evidence: BatchReadbackEvidence<Deadline>,
) -> BatchReadbackAction<Deadline> {
    match evidence {
        BatchReadbackEvidence::Missing => BatchReadbackAction::Contain,
        BatchReadbackEvidence::OwnerObsolete => BatchReadbackAction::Preserve,
        BatchReadbackEvidence::OwnerLive {
            deadline,
            remaining_ns,
            observed_remaining_ns,
        } => match mode {
            BatchReadbackMode::ObserveOnly => BatchReadbackAction::Preserve,
            BatchReadbackMode::RetryPartialBatch => BatchReadbackAction::Retry(deadline),
            BatchReadbackMode::ConfirmUnacknowledgedWrite => {
                if observed_remaining_ns >= remaining_ns {
                    BatchReadbackAction::Preserve
                } else {
                    BatchReadbackAction::Contain
                }
            }
        },
    }
}

/// How to settle a receiver for which the runtime returned negative evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingReceiverAction {
    KeepForRetry,
    RecordInvalid,
    ReportUnsettled,
}

/// Rule — After local drain, a never-sent confirmation permits retry with cleared settlement evidence. Otherwise missing receiver evidence is invalid under containment and unsettled under the legacy policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_receiver_result(local_drained, confirmation, contains_failures, result)))]
pub fn missing_receiver_action(
    local_drained: bool,
    confirmation: ReceiverConfirmationCustody,
    contains_failures: bool,
) -> MissingReceiverAction {
    if local_drained && matches!(confirmation, ReceiverConfirmationCustody::NeverSent) {
        MissingReceiverAction::KeepForRetry
    } else if contains_failures {
        MissingReceiverAction::RecordInvalid
    } else {
        MissingReceiverAction::ReportUnsettled
    }
}

/// How to handle a registration for one transport receiver identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverRegistration {
    Insert,
    ReplaceUnsent,
    Preserve,
    Refuse,
}

/// Use the recorded confirmation for an existing registration, if one exists.
/// Rule — The capacity limit applies only to new receiver identities. An existing receiver can be replaced only while its confirmation has never been sent and the receiver has not been observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_registration_result(confirmation, count, limit, result)))]
pub fn receiver_registration_action(
    confirmation: Option<ReceiverConfirmationCustody>,
    count: usize,
    limit: usize,
) -> ReceiverRegistration {
    match confirmation {
        Some(ReceiverConfirmationCustody::NeverSent) => ReceiverRegistration::ReplaceUnsent,
        Some(_) => ReceiverRegistration::Preserve,
        None if count < limit => ReceiverRegistration::Insert,
        None => ReceiverRegistration::Refuse,
    }
}

/// Evidence sampled for one event in the transport handshake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverHandshake {
    /// Observe the recorded confirmation, if the identity is registered.
    Observe(Option<ReceiverConfirmationCustody>),
    BeginConfirmation {
        current: bool,
        registered: bool,
    },
    AcknowledgeConfirmation {
        current: bool,
        registered: bool,
    },
}

/// The one custody change to apply while holding the receiver lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverHandshakeAction {
    Ignore,
    RecordObservation,
    RefuseConfirmation,
    RecordPossibleDelivery,
    RecordAcknowledgement,
}

// Rule — An observation advances only never-sent custody. Confirmation may start or be recorded only for a current, registered identity. Record possible delivery before admitting the send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_handshake_result(event, result)))]
pub fn receiver_handshake_action(event: ReceiverHandshake) -> ReceiverHandshakeAction {
    match event {
        ReceiverHandshake::Observe(Some(ReceiverConfirmationCustody::NeverSent)) => {
            ReceiverHandshakeAction::RecordObservation
        }
        ReceiverHandshake::BeginConfirmation {
            current: true,
            registered: true,
        } => ReceiverHandshakeAction::RecordPossibleDelivery,
        ReceiverHandshake::BeginConfirmation { .. } => ReceiverHandshakeAction::RefuseConfirmation,
        ReceiverHandshake::AcknowledgeConfirmation {
            current: true,
            registered: true,
        } => ReceiverHandshakeAction::RecordAcknowledgement,
        ReceiverHandshake::Observe(_) | ReceiverHandshake::AcknowledgeConfirmation { .. } => {
            ReceiverHandshakeAction::Ignore
        }
    }
}

// Rule — A heartbeat receipt can publish only while the original deadline is still current and strictly future.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_receipt_result(current_ns, captured_ns, result)))]
pub fn heartbeat_receipt_is_current(current_ns: i128, captured_ns: i128) -> bool {
    lease_span_is_live(current_ns) && current_ns == captured_ns
}

/// Select the deadline to reserve and whether the attempt is the final one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatWriteWindow {
    ShareLease { reserve_ns: u64 },
    UseStoreBudget { latch_final: bool },
}

/// Admission before a heartbeat chooses its Store write window.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeartbeatAttemptAdmission {
    Refuse,
    ReadSpan,
    Live(u128),
}

// Rule — A latched final attempt refuses before any span observation. Otherwise the write window receives only the exact strictly positive span.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_attempt_admission_result(final_attempted, remaining_ns, result)))]
pub fn heartbeat_attempt_admission(
    final_attempted: bool,
    remaining_ns: Option<i128>,
) -> HeartbeatAttemptAdmission {
    if final_attempted {
        return HeartbeatAttemptAdmission::Refuse;
    }
    match remaining_ns {
        None => HeartbeatAttemptAdmission::ReadSpan,
        Some(remaining) if lease_span_is_live(remaining) => {
            HeartbeatAttemptAdmission::Live(remaining as u128)
        }
        Some(_) => HeartbeatAttemptAdmission::Refuse,
    }
}

/// Which exact instant to return after calculating a heartbeat retry's proposed wake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeartbeatWakeBound {
    Now,
    Proposed,
    FinalWindow,
}

// Rule — Select the earlier proposed wake or final window, clamped to the current sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_retry_wake_bound_result(proposed_ns, final_window_ns, result)))]
pub fn heartbeat_retry_wake_bound(proposed_ns: i128, final_window_ns: i128) -> HeartbeatWakeBound {
    if !lease_span_is_live(proposed_ns) || !lease_span_is_live(final_window_ns) {
        HeartbeatWakeBound::Now
    } else if proposed_ns <= final_window_ns {
        HeartbeatWakeBound::Proposed
    } else {
        HeartbeatWakeBound::FinalWindow
    }
}

// Rule — Share the lease only for a first write that enters the response window and has two response windows left. Otherwise allow the store budget and latch final when a spaced retry cannot fit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_write_window_result(remaining_ns, prior_failures, store_ms, response_ns, result)))]
pub fn heartbeat_write_window(
    remaining_ns: u128,
    prior_failures: u32,
    store_ms: u64,
    response_ns: u64,
) -> HeartbeatWriteWindow {
    let store_ns = u128::from(store_ms) * 1_000_000;
    let response_ns = u128::from(response_ns);
    let overlaps = remaining_ns < store_ns + response_ns;
    if prior_failures == 0 && overlaps && remaining_ns >= 2 * response_ns {
        let half_lease = remaining_ns / 2;
        let cap = u128::from(store_ms / 2) * 1_000_000;
        let reserve = if half_lease < cap { half_lease } else { cap };
        HeartbeatWriteWindow::ShareLease {
            reserve_ns: if reserve <= u128::from(u64::MAX) {
                reserve as u64
            } else {
                u64::MAX
            },
        }
    } else {
        let spacing_ns = u128::from(heartbeat_retry_spacing_ms(prior_failures)) * 1_000_000;
        HeartbeatWriteWindow::UseStoreBudget {
            latch_final: remaining_ns < response_ns + spacing_ns,
        }
    }
}

/// Guard the generation that identifies one retry episode.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatEpisodeStart {
    Keep,
    Start(u64),
    Exhausted,
}

// Rule — Keep a retained episode even at the generation limit. Only a new episode consumes the next generation, and exhaustion leaves no new episode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_episode_start_result(retained, generation, result)))]
pub fn heartbeat_episode_start(retained: bool, generation: u64) -> HeartbeatEpisodeStart {
    if retained {
        HeartbeatEpisodeStart::Keep
    } else if generation == u64::MAX {
        HeartbeatEpisodeStart::Exhausted
    } else {
        HeartbeatEpisodeStart::Start(generation + 1)
    }
}

/// Local validity facts sampled under the authority watch lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityObservation<Deadline, Mark> {
    Live {
        until: Deadline,
        heartbeat_mark: Option<Mark>,
        remaining_ns: i128,
    },
    ReceiverCancelled,
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthoritySignal<Reason> {
    Observe,
    Revoke(Reason),
    CancelReceiver(Reason),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthoritySignalAction<Deadline, Mark, Reason> {
    Keep,
    Expire {
        until: Deadline,
        heartbeat_mark: Option<Mark>,
    },
    Revoke(Reason),
    CancelReceiver {
        until: Deadline,
        reason: Reason,
    },
    AlreadyCancelled,
}

// Rule — Expiry wins over revocation and receiver cancellation and retains the original lease and heartbeat mark. Before expiry, apply the requested cause once. Only a previously cancelled receiver acknowledges a repeated cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_signal_result(observation, signal, result)))]
pub fn authority_signal_action<Deadline: Copy, Mark: Copy, Reason: Copy>(
    observation: AuthorityObservation<Deadline, Mark>,
    signal: AuthoritySignal<Reason>,
) -> AuthoritySignalAction<Deadline, Mark, Reason> {
    match observation {
        AuthorityObservation::Live {
            until,
            heartbeat_mark,
            remaining_ns,
        } => {
            if remaining_ns <= 0 {
                return AuthoritySignalAction::Expire {
                    until,
                    heartbeat_mark,
                };
            }
            match signal {
                AuthoritySignal::Observe => AuthoritySignalAction::Keep,
                AuthoritySignal::Revoke(reason) => AuthoritySignalAction::Revoke(reason),
                AuthoritySignal::CancelReceiver(reason) => {
                    AuthoritySignalAction::CancelReceiver { until, reason }
                }
            }
        }
        AuthorityObservation::ReceiverCancelled
            if matches!(signal, AuthoritySignal::CancelReceiver(_)) =>
        {
            AuthoritySignalAction::AlreadyCancelled
        }
        AuthorityObservation::ReceiverCancelled | AuthorityObservation::Closed => {
            AuthoritySignalAction::Keep
        }
    }
}

/// The authority state after observing the current local deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityRetirementState {
    Live,
    ReceiverCancelled,
    Expired,
    Retiring,
    RetryExpired,
    Unpublished,
    Revoked,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityRetirement<Intent> {
    Start(Intent),
    Continue,
    Refuse,
}

// Rule — Start retirement only from live custody, with the requested intent. Continue from retained custody without replacing its cause. Ordinary expiry and revocation refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_retirement_result(state, intent, result)))]
pub fn authority_retirement<Intent: Copy>(
    state: AuthorityRetirementState,
    intent: Intent,
) -> AuthorityRetirement<Intent> {
    match state {
        AuthorityRetirementState::Live => AuthorityRetirement::Start(intent),
        AuthorityRetirementState::ReceiverCancelled
        | AuthorityRetirementState::Retiring
        | AuthorityRetirementState::RetryExpired
        | AuthorityRetirementState::Unpublished => AuthorityRetirement::Continue,
        AuthorityRetirementState::Expired | AuthorityRetirementState::Revoked => {
            AuthorityRetirement::Refuse
        }
    }
}

/// The mark retained from the expired owner and its exact deadline comparison.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryExpiryEvidence {
    pub generation: u64,
    pub deadline_delta_ns: i128,
}

// Rule — A retry retirement requires the expired owner's own deadline and the current transient generation. Return that exact mark.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_expiry_mark_result(generation, evidence, result)))]
pub fn retry_expiry_mark(
    generation: u64,
    evidence: Option<RetryExpiryEvidence>,
) -> Option<RetryExpiryEvidence> {
    match evidence {
        Some(mark) if mark.generation == generation && mark.deadline_delta_ns == 0 => Some(mark),
        _ => None,
    }
}

/// Evidence that a confirmed receiver binding can supersede cleanup history.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanupReplacement {
    pub prior_epoch: u64,
    pub observed_epoch: u64,
    pub prior_binding: [u8; 32],
    pub observed_binding: [u8; 32],
    pub confirmed: bool,
}

// Rule — Only a confirmed different binding at the same or newer epoch can
// clear inactive cleanup history. An in-flight attempt keeps its history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_replacement_result(active, observation, result)))]
pub fn cleanup_replacement_clears(active: bool, observation: Option<CleanupReplacement>) -> bool {
    let Some(evidence) = observation else {
        return false;
    };
    if active || !evidence.confirmed || evidence.observed_epoch < evidence.prior_epoch {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 32,
            observation == Some(evidence),
            !active && evidence.confirmed && evidence.observed_epoch >= evidence.prior_epoch,
            cleanup_binding_prefix(evidence.prior_binding@, evidence.observed_binding@, index as int),
        decreases 32 - index,
    ))]
    while index < 32 {
        let prior = evidence.prior_binding[index];
        let observed = evidence.observed_binding[index];
        if prior != observed {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(evidence.prior_binding@[index as int] == prior);
                assert(evidence.observed_binding@[index as int] == observed);
                assert(!cleanup_binding_prefix(evidence.prior_binding@, evidence.observed_binding@, 32));
            }
            return true;
        }
        index += 1;
    }
    false
}

/// Receiver cleanup history retained independently of an active attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanupHistory<Binding> {
    pub binding: Binding,
    pub epoch: u64,
}

/// History changes to apply after removing the completed attempt's active slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupHistoryAction<Binding> {
    Preserve,
    Clear,
    RecordFailure(CleanupHistory<Binding>),
}

// Rule — An acknowledgement clears history only if its epoch covers the
// retained entry. A failed attempt with a captured binding retains the prior
// binding if present and records the highest observed epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_history_result(acknowledged, captured, epoch, prior, result)))]
pub fn cleanup_history_action<Binding: Copy>(
    acknowledged: bool,
    captured: Option<Binding>,
    epoch: u64,
    prior: Option<CleanupHistory<Binding>>,
) -> CleanupHistoryAction<Binding> {
    if acknowledged {
        if let Some(prior) = prior {
            if prior.epoch > epoch {
                return CleanupHistoryAction::Preserve;
            }
        }
        return CleanupHistoryAction::Clear;
    }
    let Some(binding) = captured else {
        return CleanupHistoryAction::Preserve;
    };
    let mut history = match prior {
        Some(history) => history,
        None => CleanupHistory { binding, epoch },
    };
    if history.epoch < epoch {
        history.epoch = epoch;
    }
    CleanupHistoryAction::RecordFailure(history)
}

// Rule — Admit a new prompt only when the owner and any applicable member deadline both strictly outlast the same heartbeat window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prompt_admission_result(owner_ns, member_ns, window_ns, result)))]
pub fn prompt_admitted(owner_ns: i128, member_ns: Option<i128>, window_ns: u64) -> bool {
    let window = i128::from(window_ns);
    owner_ns > window && !matches!(member_ns, Some(remaining) if remaining <= window)
}

/// The first action under the retained authority's cleanup lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementEntry<Settlement> {
    Replay(Settlement),
    Refuse,
    Proceed,
}

// Rule — Replay the exact cached settlement even after the slot changed.
// An unsettled attempt requires the exact retained authority before effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_entry_result(cached, owns_slot, result)))]
pub fn retirement_entry<Settlement: Copy>(
    cached: Option<Settlement>,
    owns_slot: bool,
) -> RetirementEntry<Settlement> {
    match cached {
        Some(settlement) => RetirementEntry::Replay(settlement),
        None if owns_slot => RetirementEntry::Proceed,
        None => RetirementEntry::Refuse,
    }
}

/// The effects on the exact retained slot after retirement completes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementSlotAction {
    Preserve,
    ClearPacing,
    ClearPacingAndRemove,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetirementCompletion<Settlement> {
    pub slot: RetirementSlotAction,
    pub settlement: Settlement,
}

/// An exact slot has an optional pending acquisition. An absent or different
/// slot contributes no local ownership changes.
// Rule — Completion caches the exact settlement. Clear pacing only for the
// exact slot and remove it only after there is no pending acquisition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_completion_result(settlement, pending_in_exact_slot, result)))]
pub fn retirement_completion<Settlement: Copy>(
    settlement: Settlement,
    pending_in_exact_slot: Option<bool>,
) -> RetirementCompletion<Settlement> {
    let slot = match pending_in_exact_slot {
        None => RetirementSlotAction::Preserve,
        Some(true) => RetirementSlotAction::ClearPacing,
        Some(false) => RetirementSlotAction::ClearPacingAndRemove,
    };
    RetirementCompletion { slot, settlement }
}

/// Compute receipt cadence before the caller caps the wake at lease expiry.
// Rule — Keep the retry reserve free when choosing the next heartbeat, bounded
// by the minimum retry spacing and the normal heartbeat interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires minimum_ns <= normal_ns, ensures heartbeat_wake_result(remaining_ns, reserve_ns, minimum_ns, normal_ns, result)))]
pub fn heartbeat_wake_interval_ns(
    remaining_ns: u128,
    reserve_ns: u64,
    minimum_ns: u64,
    normal_ns: u64,
) -> u64 {
    let reserve = reserve_ns as u128;
    if remaining_ns <= reserve + minimum_ns as u128 {
        minimum_ns
    } else if remaining_ns >= reserve + normal_ns as u128 {
        normal_ns
    } else {
        (remaining_ns - reserve) as u64
    }
}

/// Determine the pause before the next member heartbeat attempt.
// Rule — The first two failures use successive doubled delays. Further failures use 1000 milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_retry_spacing_result(prior_failures, result)))]
pub const fn heartbeat_retry_spacing_ms(prior_failures: u32) -> u64 {
    match prior_failures {
        0 => 250,
        1 => 500,
        _ => 1_000,
    }
}

/// Where to start counting the wait after a transient failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatRetryWake {
    ConfirmedExpiry,
    FromEpisodeStart,
    FromReport,
}

/// The updated failure count and the clock inputs for the next wake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeartbeatTransientRetry {
    pub failures: u32,
    pub spacing_ms: u64,
    pub wake: HeartbeatRetryWake,
}

// Rule — Record exactly one failure up to the counter limit. A latched episode waits for expiry. Only the first, short-budget failure counts its call duration toward spacing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_transient_retry_result(prior_failures, final_attempted, remaining_ns, store_budget_ns, result)))]
pub fn heartbeat_transient_retry(
    prior_failures: u32,
    final_attempted: bool,
    remaining_ns: u128,
    store_budget_ns: u64,
) -> HeartbeatTransientRetry {
    let wake = if final_attempted {
        HeartbeatRetryWake::ConfirmedExpiry
    } else if prior_failures == 0 && remaining_ns < store_budget_ns as u128 {
        HeartbeatRetryWake::FromEpisodeStart
    } else {
        HeartbeatRetryWake::FromReport
    };
    HeartbeatTransientRetry {
        failures: prior_failures.saturating_add(1),
        spacing_ms: heartbeat_retry_spacing_ms(prior_failures),
        wake,
    }
}

// Rule — Transient evidence preserves the episode generation and exists only after a recorded failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heartbeat_transient_generation_result(prior_failures, generation, result)))]
pub fn heartbeat_transient_generation(prior_failures: u32, generation: u64) -> Option<u64> {
    if prior_failures == 0 {
        None
    } else {
        Some(generation)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalMemberRow<'a> {
    Missing,
    Exact { index: usize, member: &'a Member },
    Duplicate { first: usize, second: usize },
}

// Rule — A local receipt refers to exactly one row bearing the requested member identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_member_row_result(sample, instance_id, result)))]
pub fn local_member_row<'a>(sample: &'a Membership, instance_id: &str) -> LocalMemberRow<'a> {
    let mut first = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sample.members@.len(),
            local_match_prefix(sample, instance_id, index as int, first),
        decreases sample.members@.len() - index,
    ))]
    while index < sample.members.len() {
        if sample.members[index].instance_id.as_str() == instance_id {
            if let Some(previous) = first {
                return LocalMemberRow::Duplicate {
                    first: previous,
                    second: index,
                };
            }
            first = Some(index);
        }
        index += 1;
    }
    match first {
        None => LocalMemberRow::Missing,
        Some(index) => LocalMemberRow::Exact {
            index,
            member: &sample.members[index],
        },
    }
}

// Rule — A confirmed local renewal needs one live, non-draining row on the current protocol. Duplicate or incompatible local evidence takes precedence over expiry or drain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_local_membership_result(row, now_ms, result)))]
pub fn confirmed_local_membership(
    row: LocalMemberRow<'_>,
    now_ms: i64,
) -> Result<i64, OwnershipError> {
    let member = match row {
        LocalMemberRow::Missing => return Err(OwnershipError::Stale),
        LocalMemberRow::Duplicate { .. } => return Err(OwnershipError::IncompatibleProtocol),
        LocalMemberRow::Exact { member, .. } => member,
    };
    if member.protocol != PROTOCOL_VERSION {
        return Err(OwnershipError::IncompatibleProtocol);
    }
    if member.draining || !member.is_live(now_ms) {
        return Err(OwnershipError::Stale);
    }
    Ok(member.expires_at_ms)
}

/// Local receipt before the legacy caller applies the observed store deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyMemberReceipt {
    Missing,
    Duplicate,
    Draining,
    Expiry(i64),
}

// Rule — Legacy membership renewal reports absence and ambiguity separately. A sole row that is not draining supplies the original store expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_local_membership_result(row, result)))]
pub fn legacy_local_membership(row: LocalMemberRow<'_>) -> LegacyMemberReceipt {
    match row {
        LocalMemberRow::Missing => LegacyMemberReceipt::Missing,
        LocalMemberRow::Duplicate { .. } => LegacyMemberReceipt::Duplicate,
        LocalMemberRow::Exact { member, .. } => {
            if member.draining {
                LegacyMemberReceipt::Draining
            } else {
                LegacyMemberReceipt::Expiry(member.expires_at_ms)
            }
        }
    }
}

// Rule — A durable drain receipt must contain exactly one live local row with its draining flag set.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drained_local_membership_result(row, now_ms, result)))]
pub fn drained_local_membership(
    row: LocalMemberRow<'_>,
    now_ms: i64,
) -> Result<i64, OwnershipError> {
    let LocalMemberRow::Exact { member, .. } = row else {
        return Err(OwnershipError::Stale);
    };
    if member.is_live(now_ms) && member.draining {
        Ok(member.expires_at_ms)
    } else {
        Err(OwnershipError::Stale)
    }
}

/// Validity of the last membership view at the publication clock sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembershipWatchState {
    Unavailable,
    Live,
    Expired,
}

/// A retained view is live only strictly before expiry. Preserve the
/// distinction between a missing view and a spent retained view.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures membership_watch_state_result(remaining_ns, state)))]
pub fn membership_watch_state(remaining_ns: Option<i128>) -> MembershipWatchState {
    match remaining_ns {
        Some(span) if lease_span_is_live(span) => MembershipWatchState::Live,
        Some(_) => MembershipWatchState::Expired,
        None => MembershipWatchState::Unavailable,
    }
}

/// The ownership watch advertises exactly live, non-draining rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_routing_member_result(member, now_ms, result)))]
pub fn watch_routing_member(member: &Member, now_ms: i64) -> bool {
    !member.draining && member.is_live(now_ms)
}

/// A sorted slice repeats an identity exactly when adjacent entries agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sorted_membership_ids_repeat_result(ids@, result)))]
pub fn sorted_membership_ids_repeat(ids: &[&str]) -> bool {
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index,
            index <= ids.len() || ids.len() == 0,
            forall |i: int| 1 <= i < index && i < ids@.len()
                ==> #[trigger] ids@[i]@ != ids@[i - 1]@,
        decreases ids.len() as int - index as int,
    ))]
    while index < ids.len() {
        if ids[index - 1] == ids[index] {
            return true;
        }
        index += 1;
    }
    false
}

/// The view to record and the routing generation events it carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembershipWatchPlan {
    Confirm { generation_increment: u64 },
    Withdraw { generation_increment: u64 },
}

// Rule — Record a live candidate as confirmed. Advance routing generation for each withdrawal and each new or changed confirmation, including both events when reconfirming after expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures membership_watch_result(previous, candidate_live, eligibility_changed, result)))]
pub fn membership_watch_plan(
    previous: MembershipWatchState,
    candidate_live: bool,
    eligibility_changed: bool,
) -> MembershipWatchPlan {
    use MembershipWatchPlan::*;
    use MembershipWatchState::*;

    match (previous, candidate_live) {
        (Unavailable, false) => Withdraw {
            generation_increment: 0,
        },
        (_, false) => Withdraw {
            generation_increment: 1,
        },
        (Expired, true) => Confirm {
            generation_increment: 2,
        },
        (Unavailable, true) => Confirm {
            generation_increment: 1,
        },
        (Live, true) => Confirm {
            generation_increment: if eligibility_changed { 1 } else { 0 },
        },
    }
}

// Rule — Only a requested Agent's first exact observation, with a nonzero epoch on the current protocol and a named foreign member, supplies its observed lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_owner_result(removed_candidate, owner, local_member, remaining_ms, result)))]
pub fn reconciliation_owner_lifetime(
    removed_candidate: bool,
    owner: OwnerIdentity<'_>,
    local_member: &str,
    remaining_ms: u64,
) -> Option<u64> {
    if !removed_candidate
        || owner.protocol != PROTOCOL_VERSION
        || owner.epoch == 0
        || owner.instance_id.is_empty()
        || owner.instance_id == local_member
    {
        None
    } else {
        Some(remaining_ms)
    }
}

// Rule — Only a claim-eligible foreign preference defers an unowned Agent at the projected store time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preferred_reconciliation_result(preference, local_member, sample_ms, elapsed_ms, result)))]
pub fn preferred_reconciliation_defer(
    preference: Result<Option<&Member>, OwnershipError>,
    local_member: &str,
    sample_ms: i64,
    elapsed_ms: i64,
) -> bool {
    let Ok(Some(preferred)) = preference else {
        return false;
    };
    if preferred.instance_id.as_str() == local_member {
        return false;
    }
    let projected =
        crate::fenced_timeout::saturate_timestamp(i128::from(sample_ms) + i128::from(elapsed_ms));
    preferred.can_claim(projected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantPlacementRefresh {
    RenewMember,
    ReadPlacement,
}

// Rule — Renew for local headroom at or below the grant threshold. Contained maintenance also needs the retry lock and no active heartbeat episode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_placement_refresh_result(remaining_ns, minimum_ns, contained, active_episode, result)))]
pub fn grant_placement_refresh(
    remaining_ns: u128,
    minimum_ns: u128,
    contained: bool,
    active_episode: Option<bool>,
) -> GrantPlacementRefresh {
    if lease_span_exceeds_minimum(remaining_ns, minimum_ns) {
        return GrantPlacementRefresh::ReadPlacement;
    }
    match (contained, active_episode) {
        (false, _) | (true, Some(false)) => GrantPlacementRefresh::RenewMember,
        (true, _) => GrantPlacementRefresh::ReadPlacement,
    }
}
