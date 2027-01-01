//! Qualify the original Home identity at outbox delivery and settlement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_home_rules_spec.rs");

// Rule — Every recorded runtime coordinate must match the exact observed member; a supplied generation must parse and agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migrated_home_runtime_rule(recorded, member, recorded_generation, generation, result)))]
pub fn migrated_home_runtime(
    recorded: (&str, &str),
    member: Option<(&str, &str)>,
    recorded_generation: Option<Option<u64>>,
    generation: u64,
) -> bool {
    match member {
        Some((name, uid)) => {
            name == recorded.0
                && uid == recorded.1
                && (recorded_generation.is_none() || recorded_generation == Some(Some(generation)))
        }
        None => false,
    }
}

// Rule — Accept a migrated reservation only when its operation and generation are both present and exact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migrated_home_reservation_rule(operation, recovered, recorded, generation, result)))]
pub fn migrated_home_reservation(
    operation: &str,
    recovered: Option<&str>,
    recorded: Option<u64>,
    generation: u64,
) -> bool {
    recovered == Some(operation) && recorded == Some(generation)
}

// Rule — The confirmed allocation name and UID must equal the receipt's native authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_home_allocation_rule(name, uid, recorded_name, recorded_uid, result)))]
pub fn confirmed_home_allocation(
    name: &str,
    uid: &str,
    recorded_name: Option<&str>,
    recorded_uid: &str,
) -> bool {
    recorded_name == Some(name) && recorded_uid == uid
}

// Rule — The original dispatch must have a positive fence within the debt's authority and a positive runtime generation. Equal-fence dispatches must retain the exact operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_dispatch_fence_rule(dispatch, origin, generation, result)))]
pub fn home_dispatch_fence(dispatch: (u64, &str), origin: (u64, &str), generation: u64) -> bool {
    dispatch.0 > 0
        && dispatch.0 <= origin.0
        && (dispatch.0 < origin.0 || dispatch.1 == origin.1)
        && generation > 0
}

// Rule — A Home finality evidence ID may occupy at most 256 UTF-8 bytes.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_evidence_id_size_rule(evidence_id, result)))]
pub fn home_evidence_id_fits(evidence_id: &str) -> bool {
    evidence_id.as_bytes().len() <= 256
}

// Rule — Grouped Home finality requires a nonempty target list with exactly one receipt per target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_finality_count_rule(targets, evidence, result)))]
pub fn home_finality_count_matches(targets: usize, evidence: usize) -> bool {
    targets != 0 && targets == evidence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeTargetKind {
    Confirmed,
    Dispatched,
    Reservation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeFinalityEvidence<D, R> {
    Confirmed,
    Dispatched(D),
    Reservation(R),
    Invalid,
}

// Rule — A confirmed target needs neither specialized receipt. A dispatched or reserved target needs just its own exact receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_finality_evidence_rule(target, dispatched, reservation, result)))]
pub fn home_finality_evidence<D, R>(
    target: HomeTargetKind,
    dispatched: Option<D>,
    reservation: Option<R>,
) -> HomeFinalityEvidence<D, R> {
    match (target, dispatched, reservation) {
        (HomeTargetKind::Confirmed, None, None) => HomeFinalityEvidence::Confirmed,
        (HomeTargetKind::Dispatched, Some(receipt), None) => {
            HomeFinalityEvidence::Dispatched(receipt)
        }
        (HomeTargetKind::Reservation, None, Some(receipt)) => {
            HomeFinalityEvidence::Reservation(receipt)
        }
        _ => HomeFinalityEvidence::Invalid,
    }
}

// Rule — Dispatched Home cleanup uses the original provider operation under the same Sandbox and accepted scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_dispatch_authority_rule(original, sandbox, scope, result)))]
pub fn home_dispatch_authority(original: bool, sandbox: bool, scope: bool) -> bool {
    original && sandbox && scope
}

// Rule — A delete acknowledgement is usable only when valid and linked to both the exact original receipt and debt key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_delete_ack_rule(valid, original, operation, debt_key, result)))]
pub fn home_delete_ack(valid: bool, original: bool, operation: &str, debt_key: &str) -> bool {
    valid && original && operation == debt_key
}

// Rule — Finality must be valid and identify the exact retained delete receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_delete_finality_rule(valid, exact_ack, result)))]
pub fn home_delete_finality(valid: bool, exact_ack: bool) -> bool {
    valid && exact_ack
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchedHomeTarget<D, C> {
    Dispatched(D),
    Confirmed(C),
    Reservation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchedHomeRoute<D, C> {
    Known(D),
    ReadFailedCreate(C),
    Refuse,
}

// Rule — Reuse the original dispatch, or look up a failed Create only for a confirmed Home debt.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures dispatched_home_route_rule(target, home_debt, route)))]
pub fn dispatched_home_route<D, C>(
    target: DispatchedHomeTarget<D, C>,
    home_debt: bool,
) -> DispatchedHomeRoute<D, C> {
    match target {
        DispatchedHomeTarget::Dispatched(target) => DispatchedHomeRoute::Known(target),
        DispatchedHomeTarget::Confirmed(home) if home_debt => {
            DispatchedHomeRoute::ReadFailedCreate(home)
        }
        _ => DispatchedHomeRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeDeleteDispatch<A> {
    Reuse(A),
    RequestAndCheckpoint,
}

// Rule — Reuse the complete durable DELETE acknowledgment; only an absent acknowledgment requests a new checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures home_delete_dispatch_rule(retained, action)))]
pub fn home_delete_dispatch<A>(retained: Option<A>) -> HomeDeleteDispatch<A> {
    match retained {
        Some(receipt) => HomeDeleteDispatch::Reuse(receipt),
        None => HomeDeleteDispatch::RequestAndCheckpoint,
    }
}
