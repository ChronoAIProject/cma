//! Decide whether the credential of a Create was requested and never answered.

use super::super::operation_claim_rules::LostIssuance;
use super::super::operator_retirement_rules::CredentialOwner;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the provider has said about one issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintState {
    Unknown,
    Accepted,
}

/// The credential of a Sandbox before its first key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FirstCredential<'a, C, P> {
    pub sandbox: &'a str,
    pub claimed_sandbox: &'a str,
    pub owner: CredentialOwner,
    pub generation: u64,
    pub current: Option<&'a C>,
    pub pending: Option<&'a P>,
}

/// Rule — Only the claimed Sandbox itself can lose its first key: a managed credential without any generation, current key or pending key.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures first_credential_rule(credential, open)))]
pub fn first_credential_is_open<C, P>(credential: &FirstCredential<'_, C, P>) -> bool {
    credential.sandbox == credential.claimed_sandbox
        && matches!(
            credential.owner,
            CredentialOwner::Managed | CredentialOwner::ManagedConnection
        )
        && credential.generation == 0
        && credential.current.is_none()
        && credential.pending.is_none()
}

/// The stored issuance beside the operation that lost it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LostMint<'a, 'r> {
    pub sandbox: &'a str,
    pub issued_sandbox: &'a str,
    pub owner: &'a str,
    pub issued_owner: &'a str,
    /// The issuance that the operation derives, and the one that is stored.
    pub operation: &'a str,
    pub issued_operation: &'a str,
    pub generation: u64,
    pub state: MintState,
    /// The provider identity and the digest of the recorded request.
    pub prepared: Option<(&'r str, &'r str)>,
    pub holder: &'a str,
    pub issued_fence: u64,
    pub admitted_fence: u64,
    pub claimed_fence: u64,
    pub member: &'a str,
    pub lost: LostIssuance,
}

/// Rule — The stored issuance must be the first one of this operation, under its admission fence and a named holder, and still unanswered. A predecessor's issuance also needs a later claim by another member. Only its recorded request goes on.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures lost_mint_rule(mint, request)))]
pub fn unanswered_mint<'r>(mint: &LostMint<'_, 'r>) -> Option<(&'r str, &'r str)> {
    let recorded = mint.issued_sandbox == mint.sandbox
        && mint.issued_owner == mint.owner
        && mint.issued_operation == mint.operation
        && mint.generation == 1
        && mint.issued_fence == mint.admitted_fence
        && !mint.holder.is_empty()
        && matches!(mint.state, MintState::Unknown);
    let lost = match mint.lost {
        LostIssuance::Settled => recorded,
        LostIssuance::Predecessor => {
            recorded && mint.claimed_fence > mint.issued_fence && mint.holder != mint.member
        }
    };
    if lost {
        mint.prepared
    } else {
        None
    }
}

/// Rule — The Sandbox must name exactly the guard of this issuance.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures named_guard_rule(stored, guard, named)))]
pub fn sandbox_names_guard(stored: Option<&str>, guard: &str) -> bool {
    match stored {
        Some(key) => key == guard,
        None => false,
    }
}

/// The stored guard of an issuance. A request is its provider identity and its digest.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintGuard<'a> {
    pub status: Option<&'a str>,
    pub resolved: bool,
    pub prepared: Option<(&'a str, &'a str)>,
    pub requested: (&'a str, &'a str),
}

/// Rule — The guard must still wait, without a resolution, for exactly the recorded request.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures waiting_guard_rule(guard, waits)))]
pub fn guard_waits_for_mint(guard: &MintGuard<'_>) -> bool {
    let pending = match guard.status {
        Some(status) => status == "guard_pending",
        None => false,
    };
    let same_request = match guard.prepared {
        Some((provider, digest)) => provider == guard.requested.0 && digest == guard.requested.1,
        None => false,
    };
    pending && !guard.resolved && same_request
}

/// Who reserved the guard, and under which stored fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintIssuer<'a> {
    pub issuer: Option<&'a str>,
    pub fence: Option<i64>,
    pub holder: &'a str,
    pub admitted_fence: u64,
    pub claimed_fence: u64,
    pub member: &'a str,
    pub lost: LostIssuance,
}

/// Rule — The recorded holder must have reserved the guard under a fence of this operation. A predecessor's guard was reserved by another member and before the current claim.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures mint_issuer_rule(mint, held)))]
pub fn issuer_held_the_operation(mint: &MintIssuer<'_>) -> bool {
    let (issuer, fence) = match (mint.issuer, mint.fence) {
        (Some(issuer), Some(fence)) if fence >= 0 => (issuer, fence as u64),
        _ => return false,
    };
    let reserved = !issuer.is_empty()
        && issuer == mint.holder
        && mint.admitted_fence <= fence
        && fence <= mint.claimed_fence;
    match mint.lost {
        LostIssuance::Settled => reserved,
        LostIssuance::Predecessor => {
            reserved && issuer != mint.member && fence != mint.claimed_fence
        }
    }
}

/// Rule — A stored credential proves that the provider has answered. Only without one is the issuance lost.
#[cfg_attr(verus_keep_ghost, verus_spec(lost => ensures unstored_credential_rule(credential, lost)))]
pub fn no_credential_was_stored<D>(credential: Option<&D>) -> bool {
    credential.is_none()
}

/// The identity of a settled debt row, as it is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DebtIdentity<'a, D, G> {
    pub id: Option<&'a str>,
    pub debt_key: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub resource_kind: Option<&'a str>,
    pub resource: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub status: Option<&'a str>,
    pub fence: Option<i64>,
    pub shard: Option<i64>,
    pub payload: Option<&'a D>,
    pub source_guard: Option<&'a G>,
    pub has_resolution: bool,
    pub has_prepared: bool,
    pub has_successor: bool,
    pub has_claim: bool,
}

/// The debt that an issuance leaves behind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintDebt<'a, D, G> {
    pub key: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub fence: i64,
    pub shard: i64,
    pub payload: &'a D,
    /// The value that the row records when no other debt guards it.
    pub source_guard: &'a G,
}

/// Rule — A stored text agrees only when the row has it and it is the expected one.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures debt_text_rule(stored, expected, same)))]
pub fn is_text(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(text) => text == expected,
        None => false,
    }
}

/// Rule — Only the settled credential debt of this Sandbox, owner, fence and request answers for the issuance, and no other claim, guard or successor may be left on it.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    requires
        row.payload matches Some(stored) ==> same.requires((stored, debt.payload)) && one_comparison(same, stored, debt.payload),
        row.source_guard matches Some(stored) ==> same_guard.requires((stored, debt.source_guard)) && one_comparison(same_guard, stored, debt.source_guard),
    ensures settled_debt_rule(row, debt, same, same_guard, own)
))]
pub fn debt_settles_mint<D, G>(
    row: &DebtIdentity<'_, D, G>,
    debt: &MintDebt<'_, D, G>,
    same: impl FnOnce(&D, &D) -> bool,
    same_guard: impl FnOnce(&G, &G) -> bool,
) -> bool {
    let named = is_text(row.id, debt.key)
        && is_text(row.debt_key, debt.key)
        && is_text(row.kind, "credential_revoke")
        && is_text(row.sandbox, debt.sandbox)
        && is_text(row.resource_kind, "sandbox")
        && is_text(row.resource, debt.sandbox)
        && is_text(row.owner, debt.owner)
        && is_text(row.status, "settled");
    let placed = match (row.fence, row.shard) {
        (Some(fence), Some(shard)) => fence == debt.fence && shard == debt.shard,
        _ => false,
    };
    let requested = match row.payload {
        Some(stored) => same(stored, debt.payload),
        None => false,
    };
    let unguarded = match row.source_guard {
        Some(stored) => same_guard(stored, debt.source_guard),
        None => false,
    };
    named
        && placed
        && requested
        && unguarded
        && !row.has_resolution
        && !row.has_prepared
        && !row.has_successor
        && !row.has_claim
}

/// The settlement of a debt, as it is stored. The evidence is its text without surrounding space and its full length.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DebtSettlement<'a> {
    pub fields: usize,
    pub at_ms: Option<i64>,
    pub evidence: Option<(&'a str, usize)>,
}

/// The work that settled a debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SettledWork<'a> {
    pub operation: Option<&'a str>,
    /// The issuance that this operation derives, and the one that was lost.
    pub derived: &'a str,
    pub issued: &'a str,
    pub attempts: Option<i64>,
    pub created_at_ms: Option<i64>,
    pub next_attempt_at_ms: Option<i64>,
    pub settlement: Option<DebtSettlement<'a>>,
}

/// Rule — A recorded number counts only when it is present and above zero.
#[cfg_attr(verus_keep_ghost, verus_spec(above => ensures debt_number_rule(value, above)))]
pub fn is_positive(value: Option<i64>) -> bool {
    match value {
        Some(value) => value > 0,
        None => false,
    }
}

/// Rule — The debt was settled by the named operation of this issuance, after a real attempt, with its time and an evidence of at most 256 bytes and nothing else.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures settled_mint_work_rule(work, complete)))]
pub fn settlement_is_complete(work: &SettledWork<'_>) -> bool {
    let recorded = match &work.settlement {
        Some(settlement) => {
            let evidenced = match settlement.evidence {
                Some((text, length)) => !text.is_empty() && length <= 256,
                None => false,
            };
            settlement.fields == 2 && is_positive(settlement.at_ms) && evidenced
        }
        None => false,
    };
    let named = match work.operation {
        Some(operation) => !operation.is_empty(),
        None => false,
    };
    named
        && work.derived == work.issued
        && is_positive(work.attempts)
        && is_positive(work.created_at_ms)
        && is_positive(work.next_attempt_at_ms)
        && recorded
}

/// Rule — A stored mint is judged only by both of its records together. The second one is read only when the first one agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    requires mint_records_answers(first, second),
    ensures mint_records_rule(first, second, proved)
))]
pub fn mint_records_agree(first: bool, second: impl FnOnce() -> bool) -> bool {
    first && second()
}
