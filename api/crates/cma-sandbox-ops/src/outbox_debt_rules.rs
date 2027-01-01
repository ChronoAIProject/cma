//! Stored compensation debt identity, phase and dispatch custody.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_debt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimShape {
    Missing,
    Document,
    Malformed,
}

// Rule — Revision zero and negative or missing revisions cannot identify a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_claim_revision_rule(raw, result)))]
pub fn outbox_claim_revision(raw: Option<i64>) -> Option<u64> {
    match raw {
        Some(revision) if revision > 0 => Some(revision as u64),
        _ => None,
    }
}

// Rule — An absent claim may omit its revision; an existing claim needs a revision, member, expiry and valid marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_claim_metadata_rule(shape, revision_present, revision, member, expiry, marker, result)))]
pub fn outbox_claim_metadata(
    shape: ClaimShape,
    revision_present: bool,
    revision: bool,
    member: bool,
    expiry: bool,
    marker: bool,
) -> bool {
    match shape {
        ClaimShape::Missing => !revision_present || revision,
        ClaimShape::Document => revision && member && expiry && marker,
        ClaimShape::Malformed => false,
    }
}

// Rule — Exhaustion is exactly the signed durable counter limit on either counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_counter_exhaustion_rule(attempts, revision, result)))]
pub fn outbox_counter_exhaustion(attempts: u64, revision: Option<u64>) -> bool {
    attempts == i64::MAX as u64 || revision == Some(i64::MAX as u64)
}

// Rule — A mint anchor is the later recorded activation or dispatch time, or their sole present value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_mint_anchor_rule(activated, dispatched, result)))]
pub fn outbox_mint_anchor(activated: Option<i64>, dispatched: Option<i64>) -> Option<i64> {
    match (activated, dispatched) {
        (Some(a), Some(d)) => Some(a.max(d)),
        (Some(a), None) => Some(a),
        (None, Some(d)) => Some(d),
        (None, None) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyAction {
    Ordinary,
    Fence,
    Superseded,
}

// Rule — A lineage-bearing or sealed credential debt requires a real parent fence; a missing required parent supersedes the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_custody_action_rule(lineage, sealed, parent, result)))]
pub fn credential_custody_action(lineage: bool, sealed: bool, parent: bool) -> CustodyAction {
    if !lineage && !sealed {
        CustodyAction::Ordinary
    } else if parent {
        CustodyAction::Fence
    } else {
        CustodyAction::Superseded
    }
}

// Rule — A prepared refill is eligible only when the creator, prepared payload, exact claim key and current shard all qualify.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refill_guard_rule(creator, prepared, claim, current, result)))]
pub fn refill_guard(creator: bool, prepared: bool, claim: bool, current: bool) -> bool {
    creator && prepared && claim && current
}

// Rule — Historical credential evidence must record a mint, at least one key, or explicit unobserved issuance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_credential_evidence_rule(mint, keys, unobserved, result)))]
pub fn historical_credential_evidence(mint: bool, keys: usize, unobserved: bool) -> bool {
    mint || keys > 0 || unobserved
}

// Rule — A native successor guard must belong to the same resource, owner and Sandbox, with a strictly newer retirement fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures linked_guard_scope_rule(resource, owner, sandbox, origin, successor, result)))]
pub fn linked_guard_scope(
    resource: bool,
    owner: bool,
    sandbox: bool,
    origin: u64,
    successor: u64,
) -> bool {
    resource && owner && sandbox && origin < successor
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebtPhase {
    Guard,
    Pending,
    Settled,
    DeadLetter,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Missing,
    Cleared,
    Transferred,
    NeverReserved,
    Rollback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebtClass {
    MintGuard,
    PoolCleanup,
    Credential,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DebtPhaseEvidence {
    pub phase: DebtPhase,
    pub resolution: Resolution,
    pub class: DebtClass,
    pub sandbox_origin: bool,
    pub source: bool,
    pub reservation: bool,
    pub successor: bool,
    pub settlement: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseRefusal {
    SettlementOutsideTerminal,
    Resolution,
}

// Rule — A debt can carry settlement only when terminal; each durable guard phase must retain exactly its authorized reservation and successor evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_debt_phase_rule(input, result)))]
pub fn outbox_debt_phase(input: DebtPhaseEvidence) -> Result<(), PhaseRefusal> {
    if !matches!(input.phase, DebtPhase::Settled) && input.settlement {
        return Err(PhaseRefusal::SettlementOutsideTerminal);
    }
    let valid = match input.class {
        DebtClass::MintGuard => {
            !input.source
                && match (input.phase, input.resolution) {
                    (DebtPhase::Guard, Resolution::Missing) => !input.successor,
                    (DebtPhase::Settled, Resolution::Cleared) => {
                        input.reservation && !input.settlement
                    }
                    (DebtPhase::Settled, Resolution::Transferred) => {
                        input.reservation && !input.successor && !input.settlement
                    }
                    (DebtPhase::Settled, Resolution::NeverReserved) => {
                        !input.reservation && !input.successor && !input.settlement
                    }
                    (
                        DebtPhase::Pending | DebtPhase::Settled | DebtPhase::DeadLetter,
                        Resolution::Rollback,
                    ) => input.reservation && !input.successor,
                    _ => false,
                }
        }
        DebtClass::PoolCleanup => {
            input.sandbox_origin
                && !input.source
                && matches!(input.resolution, Resolution::Missing)
                && !input.reservation
                && !input.successor
                && (!matches!(input.phase, DebtPhase::Settled) || input.settlement)
        }
        DebtClass::Credential | DebtClass::Other => {
            !matches!(input.phase, DebtPhase::Guard)
                && matches!(input.resolution, Resolution::Missing)
                && !input.reservation
                && !input.successor
                && (!input.source
                    || (matches!(input.class, DebtClass::Credential) && input.sandbox_origin))
        }
    };
    if valid {
        Ok(())
    } else {
        Err(PhaseRefusal::Resolution)
    }
}
