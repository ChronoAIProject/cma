//! Decide how one maintenance step of the ownership coordinator ends.

use super::HeartbeatError;
use crate::ownership::lease_span_is_live;
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("maintenance_rules_spec.rs");

/// How one membership heartbeat ended for its record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatOutcome<Deadline> {
    Confirmed(Deadline),
    Timeout,
    Unavailable,
    Stale,
    Invalid,
    Cancelled,
}

/// What the renewal of one owner asks of its local authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerRenewalEnd<Lease> {
    Publish(Lease),
    Contain(&'static str),
    Skip,
    Refuse(OwnershipError),
}

/// What a request to cancel one receiver found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverCancellation {
    CancelledWhileLive,
    AlreadySafelyCancelled,
    NotLive,
}

/// How an unavailable renewal is contained.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Containment {
    Cancelled,
    Settled,
    OwnerLost,
}

/// Rule — A stale or unavailable refusal keeps its name in the heartbeat record. Every other refusal is invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures rejected_heartbeat_result(*error, outcome)))]
pub fn rejected_heartbeat<Deadline>(error: &OwnershipError) -> HeartbeatOutcome<Deadline> {
    match error {
        OwnershipError::Stale => HeartbeatOutcome::Stale,
        OwnershipError::Unavailable(_) => HeartbeatOutcome::Unavailable,
        OwnershipError::Invalid(_) => HeartbeatOutcome::Invalid,
        OwnershipError::IncompatibleProtocol => HeartbeatOutcome::Invalid,
    }
}

/// Rule — A store deadline is recorded as a timeout. A store error is recorded as its refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures heartbeat_refusal_result(*error, outcome)))]
pub fn heartbeat_refusal<Deadline>(error: &HeartbeatError) -> HeartbeatOutcome<Deadline> {
    match error {
        HeartbeatError::Deadline => HeartbeatOutcome::Timeout,
        HeartbeatError::Store(error) => rejected_heartbeat(error),
    }
}

/// Rule — Only an accepted heartbeat is recorded as confirmed. A skipped one keeps the store's refusal. An unavailable one is stale once the member's lease has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures legacy_heartbeat_outcome_result(accepted, refusal, remaining_ns, outcome)))]
pub fn legacy_heartbeat_outcome<Deadline>(
    accepted: Result<Option<Deadline>, &OwnershipError>,
    refusal: Option<HeartbeatOutcome<Deadline>>,
    remaining_ns: i128,
) -> HeartbeatOutcome<Deadline> {
    match accepted {
        Ok(Some(until)) => HeartbeatOutcome::Confirmed(until),
        Ok(None) => match refusal {
            Some(refusal) => refusal,
            None => HeartbeatOutcome::Cancelled,
        },
        Err(OwnershipError::Unavailable(_)) => {
            if !lease_span_is_live(remaining_ns) {
                HeartbeatOutcome::Stale
            } else {
                match refusal {
                    Some(refusal) => refusal,
                    None => HeartbeatOutcome::Unavailable,
                }
            }
        }
        Err(error) => rejected_heartbeat(error),
    }
}

/// Rule — Every heartbeat is recorded under one name, and only a confirmed one carries a new deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures heartbeat_record_result(outcome, record)))]
pub fn heartbeat_record<Deadline>(
    outcome: HeartbeatOutcome<Deadline>,
) -> (&'static str, Option<Deadline>) {
    match outcome {
        HeartbeatOutcome::Confirmed(until) => ("confirmed", Some(until)),
        HeartbeatOutcome::Timeout => ("timeout", None),
        HeartbeatOutcome::Unavailable => ("unavailable", None),
        HeartbeatOutcome::Stale => ("stale", None),
        HeartbeatOutcome::Invalid => ("invalid", None),
        HeartbeatOutcome::Cancelled => ("cancelled", None),
    }
}

/// Rule — Only a confirmed view is withdrawn. The withdrawal is the next sequence and the next routing generation.
#[cfg_attr(verus_keep_ghost, verus_spec(withdrawn => ensures withdrawn_view_result(confirmed, withdrawn)))]
pub fn withdrawn_view(confirmed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    match confirmed {
        Some((sequence, generation)) => {
            Some((sequence.wrapping_add(1), generation.wrapping_add(1)))
        }
        None => None,
    }
}

/// Rule — A member serves while its confirmed lease runs, no drain has started and its maintenance has not failed.
#[cfg_attr(verus_keep_ghost, verus_spec(serves => ensures serving_member_result(remaining_ns, draining, failed, serves)))]
pub fn member_is_serving(remaining_ns: i128, draining: bool, failed: bool) -> bool {
    lease_span_is_live(remaining_ns) && !draining && !failed
}

/// Rule — A maintenance step stops as planned only for a drain without a failure.
#[cfg_attr(verus_keep_ghost, verus_spec(planned => ensures planned_stop_result(draining, failed, planned)))]
pub fn stop_is_planned(draining: bool, failed: bool) -> bool {
    draining && !failed
}

/// Rule — A renewal is obsolete once its owner retires or its receiver is cancelled.
#[cfg_attr(verus_keep_ghost, verus_spec(obsolete => ensures obsolete_renewal_result(retiring, receiver_cancelled, obsolete)))]
pub fn renewal_is_obsolete(retiring: bool, receiver_cancelled: bool) -> bool {
    retiring || receiver_cancelled
}

/// Rule — A returned lease is published. A renewal without an answer contains its owner under the cause. An obsolete stale owner is skipped, and every other error is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures owner_renewal_end_result(reply, obsolete, end)))]
pub fn owner_renewal_end<Lease>(
    reply: Option<Result<Lease, OwnershipError>>,
    obsolete: bool,
) -> OwnerRenewalEnd<Lease> {
    match reply {
        None => OwnerRenewalEnd::Contain("renewal_call_timeout"),
        Some(Ok(lease)) => OwnerRenewalEnd::Publish(lease),
        Some(Err(OwnershipError::Unavailable(_))) => {
            OwnerRenewalEnd::Contain("renewal_store_unavailable")
        }
        Some(Err(OwnershipError::Stale)) => {
            if obsolete {
                OwnerRenewalEnd::Skip
            } else {
                OwnerRenewalEnd::Refuse(OwnershipError::Stale)
            }
        }
        Some(Err(error)) => OwnerRenewalEnd::Refuse(error),
    }
}

/// Rule — A refused extension is no failure only while the member's lease runs and the owner's renewal is obsolete.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures refused_extension_result(member_remaining_ns, obsolete, settled)))]
pub fn refused_extension_is_settled(member_remaining_ns: i128, obsolete: bool) -> bool {
    lease_span_is_live(member_remaining_ns) && obsolete
}

/// Rule — A receiver without a live authority is an owner lost, unless its owner is retiring. A receiver cancelled before is settled.
#[cfg_attr(verus_keep_ghost, verus_spec(contained => ensures containment_result(end, retiring, contained)))]
pub fn containment(end: ReceiverCancellation, retiring: bool) -> Containment {
    match end {
        ReceiverCancellation::CancelledWhileLive => Containment::Cancelled,
        ReceiverCancellation::AlreadySafelyCancelled => Containment::Settled,
        ReceiverCancellation::NotLive => {
            if retiring {
                Containment::Settled
            } else {
                Containment::OwnerLost
            }
        }
    }
}

/// Rule — Owners are only observed when the coordinator contains failures, no retry is open, the final heartbeat window still fits into the member's lease, the store can read a batch back and the member has room for it.
#[cfg_attr(verus_keep_ghost, verus_spec(enough => ensures observation_result(contained, retrying, overrun_ns, supported, has_room, enough)))]
pub fn observation_is_enough(
    contained: bool,
    retrying: bool,
    overrun_ns: i128,
    supported: bool,
    has_room: bool,
) -> bool {
    contained && !retrying && !lease_span_is_live(overrun_ns) && supported && has_room
}

/// Rule — An unconfirmed write is read back only by a coordinator that contains failures, from a store that can do so, before the cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures write_readback_result(contained, supported, remaining_ns, read)))]
pub fn unconfirmed_write_is_read_back(
    contained: bool,
    supported: bool,
    remaining_ns: i128,
) -> bool {
    contained && supported && lease_span_is_live(remaining_ns)
}

/// Rule — Every ownership error is reported under its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures error_reason_result(*error, reason)))]
pub fn error_reason(error: &OwnershipError) -> &'static str {
    match error {
        OwnershipError::Stale => "stale",
        OwnershipError::IncompatibleProtocol => "incompatible_protocol",
        OwnershipError::Invalid(_) => "invalid",
        OwnershipError::Unavailable(_) => "unavailable",
    }
}

/// Rule — Only a serving member that contains failures asks an owner to retire its own retry expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures retry_expiry_asked_result(contained, serving, holds)))]
pub fn retry_expiry_is_asked(contained: bool, serving: bool) -> bool {
    contained && serving
}

/// Rule — A renewal passes over an owner only while failures are contained, only once it is no longer current and only if its retry expiry was retired.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures retired_owner_result(contained, current, retired, holds)))]
pub fn retired_owner_is_skipped(contained: bool, current: bool, retired: bool) -> bool {
    contained && !current && retired
}

/// Rule — The renewal of a revoked owner is awaited only if the owner was given up on purpose or its retry expiry was retired.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures revoked_renewal_result(obsolete, retired, holds)))]
pub fn revoked_renewal_goes_on(obsolete: bool, retired: bool) -> bool {
    obsolete || retired
}
