//! Custody of the durable Sandbox retirement seal.

use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    outbox_debt::{ExpectedDebtGroup, ExpectedDebtGroups},
    status::SandboxStatus,
};
use cma_types::operation_keys::CompensationDebtKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredRetirementFence {
    Absent,
    Integer(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidRetirementFence {
    Negative(i64),
    Other,
}

/// Rule — Only an absent fence inherits the current lease. A stored integer is accepted if nonnegative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_origin_fence_rule(stored, current, result)))]
pub fn retirement_origin_fence(
    stored: StoredRetirementFence,
    current: u64,
) -> Result<u64, InvalidRetirementFence> {
    match stored {
        StoredRetirementFence::Absent => Ok(current),
        StoredRetirementFence::Integer(value) if value >= 0 => Ok(value as u64),
        StoredRetirementFence::Integer(value) => Err(InvalidRetirementFence::Negative(value)),
        StoredRetirementFence::Other => Err(InvalidRetirementFence::Other),
    }
}

/// The original parent and operation named in a seal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementSealIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation: &'a str,
    pub fence: u64,
}

/// Rule — A retirement lease can read only its own parent's receipt, at a positive fence no later than its current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_seal_lineage_rule(sealed, parent, kind, matches)))]
pub fn retirement_seal_lineage(
    sealed: RetirementSealIdentity<'_>,
    parent: RetirementSealIdentity<'_>,
    kind: MajorOpKind,
) -> bool {
    sealed.sandbox == parent.sandbox
        && sealed.owner == parent.owner
        && matches!(kind, MajorOpKind::RetireSandbox)
        && sealed.operation == parent.operation
        && sealed.fence != 0
        && sealed.fence <= parent.fence
}

/// Rule — A seal must name the original admitted fence and explicitly release the owner slot.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_seal_slot_rule(sealed_fence, origin_fence, released, matches)))]
pub fn retirement_seal_slot(sealed_fence: u64, origin_fence: u64, released: Option<bool>) -> bool {
    sealed_fence == origin_fence && released == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementPublicationSource<'a> {
    StaleFence,
    Superseded,
    Retired(&'a ActiveOpLease),
    Retiring(&'a ActiveOpLease),
}

/// Rule — A current fence must name this retirement. Return the exact lease for only the two retirement statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_publication_source_rule(fence, lease, status, expected, source)))]
pub fn retirement_publication_source<'a>(
    fence: FenceCheck,
    lease: Option<&'a ActiveOpLease>,
    status: SandboxStatus,
    expected: &str,
) -> RetirementPublicationSource<'a> {
    match fence {
        FenceCheck::StaleFence => return RetirementPublicationSource::StaleFence,
        FenceCheck::Superseded => return RetirementPublicationSource::Superseded,
        FenceCheck::Current => {}
    }
    let Some(lease) = lease else {
        return RetirementPublicationSource::Superseded;
    };
    let observed = lease.observe();
    if !matches!(observed.kind, MajorOpKind::RetireSandbox) || observed.id != expected {
        return RetirementPublicationSource::Superseded;
    }
    match status {
        SandboxStatus::Retired => RetirementPublicationSource::Retired(lease),
        SandboxStatus::Retiring => RetirementPublicationSource::Retiring(lease),
        _ => RetirementPublicationSource::Superseded,
    }
}

/// Rule — Both signed retirement revision mirrors advance by one unless the signed value is already maximal.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retirement_signed_revision_rule(previous, next)))]
pub fn retirement_signed_revision(previous: i64) -> Option<i64> {
    previous.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementPublicationWrite {
    RecordEvent,
    StaleFence,
    Superseded,
}

/// Rule — Append the terminal event only after the exact retirement update applies.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_publication_write_rule(observed, step)))]
pub fn retirement_publication_write(observed: TransitionOutcome) -> RetirementPublicationWrite {
    match observed {
        TransitionOutcome::Applied => RetirementPublicationWrite::RecordEvent,
        TransitionOutcome::StaleFence => RetirementPublicationWrite::StaleFence,
        TransitionOutcome::Superseded => RetirementPublicationWrite::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementDebtIdentity<'a> {
    pub key: &'a str,
    pub kind: CompensationDebtKind,
    pub fence: Option<u64>,
}

/// Rule — A stored debt reference names exactly this key, kind and admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_debt_matches_rule(reference, candidate, matches)))]
pub fn retirement_debt_matches(
    reference: RetirementDebtIdentity<'_>,
    candidate: RetirementDebtIdentity<'_>,
) -> bool {
    use CompensationDebtKind::{
        ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup,
    };
    let same_kind = matches!(
        (reference.kind, candidate.kind),
        (ChannelUnbind, ChannelUnbind)
            | (CredentialRevoke, CredentialRevoke)
            | (HomeStorageRelease, HomeStorageRelease)
            | (PoolClaimCleanup, PoolClaimCleanup)
    );
    reference.key == candidate.key && same_kind && reference.fence == candidate.fence
}

/// Rule — Supplemental debt can use only this exact retirement origin.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_origin_matches_rule(sealed, recorded, matches)))]
pub fn retirement_origin_matches(
    sealed: RetirementSealIdentity<'_>,
    recorded: RetirementSealIdentity<'_>,
) -> bool {
    sealed.sandbox == recorded.sandbox
        && sealed.owner == recorded.owner
        && sealed.operation == recorded.operation
        && sealed.fence == recorded.fence
}

/// Rule — A supplemental key matches only the same string.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_supplement_key_rule(stored, candidate, matches)))]
pub fn retirement_supplement_key(stored: Option<&str>, candidate: &str) -> bool {
    match stored {
        Some(stored) => stored == candidate,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementFinality {
    DebtsClosed(bool),
    PoolCleanupPending(bool),
    ArchivePending(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementFinalityStep {
    Pending,
    ReadPoolCleanup,
    ReadArchive,
    Publish,
}

/// Rule — Require debt finality, pool cleanup, then archive completion before publication.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_finality_step_rule(observation, step)))]
pub fn retirement_finality_step(observation: RetirementFinality) -> RetirementFinalityStep {
    match observation {
        RetirementFinality::DebtsClosed(true) => RetirementFinalityStep::ReadPoolCleanup,
        RetirementFinality::PoolCleanupPending(false) => RetirementFinalityStep::ReadArchive,
        RetirementFinality::ArchivePending(false) => RetirementFinalityStep::Publish,
        _ => RetirementFinalityStep::Pending,
    }
}

/// Rule — Pool cleanup is scoped to the requested Sandbox and owner and the pool-cleanup kind.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures retirement_pool_claim_key_rule(sandbox, owner, key)))]
pub fn retirement_pool_claim_key<'a>(
    sandbox: &'a str,
    owner: &'a str,
) -> (&'a str, &'a str, CompensationDebtKind) {
    (sandbox, owner, CompensationDebtKind::PoolClaimCleanup)
}

/// Rule — The terminal write targets this Sandbox and fence while its status is Retiring.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures retirement_write_key_rule(sandbox, fence, key)))]
pub fn retirement_write_key(sandbox: &str, fence: u64) -> (&str, u64, SandboxStatus) {
    (sandbox, fence, SandboxStatus::Retiring)
}

/// Rule — Advance the aggregate revision before applying the retiring-state fields.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retirement_aggregate_revision_rule(previous, next)))]
pub fn retirement_aggregate_revision(previous: u64) -> Option<u64> {
    previous.checked_add(1)
}

/// Rule — A debt group owns the candidate if any saved reference has its exact key, kind and admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures retirement_debt_group_contains_rule(group, candidate, found)))]
pub fn retirement_debt_group_contains(
    group: &ExpectedDebtGroup,
    candidate: RetirementDebtIdentity<'_>,
) -> bool {
    let ExpectedDebtGroup::Debts { debts } = group else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= debts.len(),
            match group {
                ExpectedDebtGroup::Debts { debts: saved } => saved@ == debts@,
                ExpectedDebtGroup::NoEffect { .. } => false,
            },
            forall |i: int| 0 <= i < index ==> !retirement_reference_names(#[trigger] debts@[i], candidate),
        decreases debts.len() - index
    ))]
    while index < debts.len() {
        let reference = &debts[index];
        let stored = RetirementDebtIdentity {
            key: reference.key.as_str(),
            kind: reference.kind,
            fence: Some(reference.origin_fence),
        };
        if retirement_debt_matches(stored, candidate) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(retirement_reference_names(debts@[index as int], candidate));
                assert(exists|i: int| 0 <= i < debts@.len()
                    && retirement_reference_names(#[trigger] debts@[i], candidate)) by {
                    assert(0 <= index < debts@.len());
                    assert(retirement_reference_names(debts@[index as int], candidate));
                };
            }
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — Home release uses only the seal's Home group, keyed to its original release and admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures retirement_home_release_expected_rule(groups, key, admitted_fence, found)))]
pub fn retirement_home_release_expected(
    groups: &ExpectedDebtGroups,
    key: &str,
    admitted_fence: u64,
) -> bool {
    retirement_debt_group_contains(
        &groups.home,
        RetirementDebtIdentity {
            key,
            kind: CompensationDebtKind::HomeStorageRelease,
            fence: Some(admitted_fence),
        },
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementCredentialDebtRoute {
    Expected,
    ReadSupplement,
    Refuse,
}

/// Rule — A saved credential reference wins. An exact retirement origin alone permits a supplemental lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_credential_debt_route_rule(groups, candidate, sealed, origin, route)))]
pub fn retirement_credential_debt_route(
    groups: &ExpectedDebtGroups,
    candidate: RetirementDebtIdentity<'_>,
    sealed: RetirementSealIdentity<'_>,
    origin: Option<RetirementSealIdentity<'_>>,
) -> RetirementCredentialDebtRoute {
    if retirement_debt_group_contains(&groups.credential, candidate) {
        return RetirementCredentialDebtRoute::Expected;
    }
    match origin {
        Some(origin) if retirement_origin_matches(sealed, origin) => {
            RetirementCredentialDebtRoute::ReadSupplement
        }
        _ => RetirementCredentialDebtRoute::Refuse,
    }
}

/// Rule — Search all supplemental entries in order. Only an exact key comparison can accept a supplement.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires supplement_answers(
        keys, matches_key,
    ),
    ensures retirement_supplement_contains_rule(keys, matches_key, found),
))]
pub fn retirement_supplement_contains<'a, T, F: Fn(&'a T) -> bool>(
    keys: &'a [T],
    matches_key: F,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            forall|i: int| 0 <= i < keys@.len() ==> #[trigger] matches_key.requires((&keys@[i],)),
            forall|i: int| 0 <= i < keys@.len() && #[trigger] matches_key.ensures((&keys@[i],), false)
                ==> !matches_key.ensures((&keys@[i],), true),
            forall|i: int| 0 <= i < index ==> !(#[trigger] matches_key.ensures((&keys@[i],), true)),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let key = &keys[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(key == &keys@[index as int]);
            assert(matches_key.requires((key,)));
        }
        if matches_key(key) {
            return true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(matches_key.ensures((key,), false));
            assert(!matches_key.ensures((key,), true));
            assert forall|i: int| 0 <= i <= index
                implies !(#[trigger] matches_key.ensures((&keys@[i],), true)) by {
                if i == index {
                    assert(&keys@[i] == key);
                }
            };
        }
        index += 1;
    }
    false
}

/// Rule — A stored seal counts only for its own parent, at the fence that admitted the retirement and with the owner slot released.
/// The admitted fence is read only for the own parent, and its refusal is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    requires retirement_seal_answers(sealed, parent, kind, origin_fence),
    ensures retirement_seal_retained_rule(sealed, parent, kind, origin_fence, released, retained)
))]
pub fn retirement_seal_retained<E>(
    sealed: RetirementSealIdentity<'_>,
    parent: RetirementSealIdentity<'_>,
    kind: MajorOpKind,
    origin_fence: impl FnOnce() -> Result<u64, E>,
    released: Option<bool>,
) -> Result<bool, E> {
    if !retirement_seal_lineage(sealed, parent, kind) {
        return Ok(false);
    }
    match origin_fence() {
        Ok(origin) => Ok(retirement_seal_slot(sealed.fence, origin, released)),
        Err(refusal) => Err(refusal),
    }
}
