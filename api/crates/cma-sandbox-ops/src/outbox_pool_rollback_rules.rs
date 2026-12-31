//! Admit the original pool claim guard and classify its durable rollback state.

use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::rules::byte_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_pool_rollback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const POOL_CLAIM_ADOPTED_EVIDENCE: &str = "pool_claim_adopted";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RollbackGuardRoute {
    Activate,
    Settlement,
    Pending,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollbackClaimGuardState {
    NotCurrent,
    ActivatedPending,
    Pending,
    Settled { evidence_id: String },
}

// Rule — Activate only a guard-pending claim and read terminal evidence only on a settled claim.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures rollback_guard_route_rule(status, route)))]
pub fn rollback_guard_route(status: OutboxStatus) -> RollbackGuardRoute {
    match status {
        OutboxStatus::GuardPending => RollbackGuardRoute::Activate,
        OutboxStatus::Settled => RollbackGuardRoute::Settlement,
        OutboxStatus::Pending | OutboxStatus::DeadLetter => RollbackGuardRoute::Pending,
    }
}

// Rule — Preserve recorded settlement evidence if it is neither empty nor the adoption marker.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures rollback_original_evidence_rule(evidence, settled)))]
pub fn rollback_original_evidence(evidence: &str) -> Option<&str> {
    if evidence.is_empty() || evidence == POOL_CLAIM_ADOPTED_EVIDENCE {
        None
    } else {
        Some(evidence)
    }
}

// Rule — The fenced parent may activate only the exact Sandbox's pool cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures rollback_guard_sandbox_rule(kind, actual, requested, admitted)))]
pub fn rollback_guard_sandbox(kind: CompensationDebtKind, actual: &str, requested: &str) -> bool {
    matches!(kind, CompensationDebtKind::PoolClaimCleanup) && actual == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackGuardClaim<'a> {
    pub key: &'a str,
    pub name: &'a str,
}

// Rule — Both the stored claim key and the original unnormalized claim name must agree before activation.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures rollback_guard_claim_rule(stored, expected, admitted)))]
pub fn rollback_guard_claim(
    stored: RollbackGuardClaim<'_>,
    expected: RollbackGuardClaim<'_>,
) -> bool {
    stored.key == expected.key && stored.name == expected.name
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackPostOrigin<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackLeaseObservation<'a> {
    pub phase: Option<&'a str>,
    pub operation: Option<&'a str>,
    pub admitted_fence: Option<i64>,
    pub write_fence: Option<i64>,
}

// Rule — A provisioning Sandbox is still able to post only while the recorded lease is executing the original admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(executing => ensures rollback_post_executing_rule(status, lease, original, executing)))]
pub fn rollback_post_executing(
    status: Option<&str>,
    lease: Option<RollbackLeaseObservation<'_>>,
    original: RollbackPostOrigin<'_>,
) -> bool {
    let Some(lease) = lease else {
        return false;
    };
    if status != Some("provisioning") || lease.phase != Some("executing") {
        return false;
    }
    let operation = match original.operation {
        Some(id) if !id.is_empty() => lease.operation == Some(id),
        _ => true,
    };
    let fence = match original.fence {
        Some(fence) if fence > 0 => {
            lease.admitted_fence == Some(fence) || lease.write_fence == Some(fence)
        }
        _ => true,
    };
    operation && fence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackClaimIdentity<'a> {
    pub debt_key: &'a str,
    pub claim_key: &'a str,
    pub pool: &'a str,
    pub normalized_claim: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackJournalGuard<'a> {
    pub identity: RollbackClaimIdentity<'a>,
    pub operation: &'a str,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackDispatchObservation<'a> {
    pub version: Option<i32>,
    pub origin: RollbackPostOrigin<'a>,
}

// Rule — An unsent journal qualifies only when guard and dispatch independently name the same original claim and admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures rollback_unsent_journal_rule(expected, original, guard, dispatch, qualified)))]
pub fn rollback_unsent_journal(
    expected: RollbackClaimIdentity<'_>,
    original: RollbackPostOrigin<'_>,
    guard: Option<RollbackJournalGuard<'_>>,
    dispatch: Option<RollbackDispatchObservation<'_>>,
) -> bool {
    let (Some(operation), Some(fence), Some(guard), Some(dispatch)) =
        (original.operation, original.fence, guard, dispatch)
    else {
        return false;
    };
    !operation.is_empty()
        && fence > 0
        && guard.identity.debt_key == expected.debt_key
        && guard.identity.claim_key == expected.claim_key
        && guard.identity.pool == expected.pool
        && guard.identity.normalized_claim == expected.normalized_claim
        && guard.operation == operation
        && guard.fence == fence as u64
        && dispatch.version == Some(1)
        && dispatch.origin.operation == Some(operation)
        && dispatch.origin.fence == Some(fence)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PoolCheckpointFields<'a> {
    pub claim_uid: Option<&'a str>,
    pub sandbox_name: Option<&'a str>,
    pub sandbox_uid: Option<&'a str>,
    pub pvc_uid: Option<&'a str>,
}

// Rule — Write each present checkpoint field in its original field order with the exact observed value.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures pool_checkpoint_fields_rule(observed, fields)))]
pub fn pool_checkpoint_fields(observed: PoolCheckpointFields<'_>) -> Vec<(&'static str, &str)> {
    let mut fields = Vec::new();
    if let Some(value) = observed.claim_uid {
        fields.push(("payload.claim_uid", value));
    }
    if let Some(value) = observed.sandbox_name {
        fields.push(("payload.last_known_sandbox_name", value));
    }
    if let Some(value) = observed.sandbox_uid {
        fields.push(("payload.last_known_sandbox_uid", value));
    }
    if let Some(value) = observed.pvc_uid {
        fields.push(("payload.last_known_pvc_uid", value));
    }
    fields
}

// Rule — No provider checkpoint write is needed when no descendant identity was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures rollback_checkpoint_required_rule(count, write)))]
pub fn rollback_checkpoint_required(count: usize) -> bool {
    count > 0
}

// Rule — A persistent Claim UID may only settle against that exact observed UID.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures rollback_checkpoint_uid_rule(recorded, observed, allowed)))]
pub fn rollback_checkpoint_uid(recorded: Option<&str>, observed: Option<&str>) -> bool {
    match recorded {
        Some(uid) => observed == Some(uid),
        None => true,
    }
}

// Rule — A guarded unsent journal write confirms finality only when exactly one parent matched.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures rollback_journal_match_rule(count, confirmed)))]
pub fn rollback_journal_match(count: u64) -> bool {
    count == 1
}

// Rule — Only the pool claim cleanup kind may reach the stored claim decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(pool_claim => ensures rollback_debt_kind_rule(kind, pool_claim)))]
pub fn rollback_debt_kind(kind: CompensationDebtKind) -> bool {
    matches!(kind, CompensationDebtKind::PoolClaimCleanup)
}

// Rule — Settlement of a claimed pool debt requires the exact original claim key.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures rollback_settlement_key_rule(actual, expected, admitted)))]
pub fn rollback_settlement_key(actual: &str, expected: &str) -> bool {
    actual == expected
}

// Rule — A UID receipt suffix must contain at least one byte.
#[cfg_attr(verus_keep_ghost, verus_spec(uid => ensures rollback_nonempty_uid_rule(observed, uid)))]
pub fn rollback_nonempty_uid(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(uid) if !uid.is_empty() => Some(uid),
        _ => None,
    }
}

// Rule — Only the exact Claim absence prefix followed by a nonempty UID names the observed Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures rollback_evidence_uid_rule(evidence, claim, start)))]
pub fn rollback_evidence_uid(evidence: &[u8], claim: &[u8]) -> Option<usize> {
    let absence = b"k8s-claim-absent:";
    let uid = b":uid:";
    if evidence.len() < absence.len() || !byte_prefix(evidence, absence) {
        return None;
    }
    let after_absence = &evidence[absence.len()..];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(after_absence@ =~= evidence@.skip(absence@.len() as int));
    }
    if after_absence.len() < claim.len() || !byte_prefix(after_absence, claim) {
        return None;
    }
    let after_claim = &after_absence[claim.len()..];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(after_claim@ =~= after_absence@.skip(claim@.len() as int));
    }
    if after_claim.len() <= uid.len() || !byte_prefix(after_claim, uid) {
        return None;
    }
    Some(absence.len() + claim.len() + uid.len())
}

// Rule — The Phase R guard transaction commits only when this attempt activated the debt.
#[cfg_attr(verus_keep_ghost, verus_spec(commit => ensures rollback_activation_commit_rule(state, commit)))]
pub fn rollback_activation_commit(state: &RollbackClaimGuardState) -> bool {
    matches!(state, RollbackClaimGuardState::ActivatedPending)
}

// Rule — Prepared refill cleanup needs the exact checkpoint UID but has no Sandbox parent requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures rollback_parent_required_rule(prepared_refill, required)))]
pub fn rollback_parent_required(prepared_refill: bool) -> bool {
    !prepared_refill
}
