//! Decide whether a stored cleanup debt is paid and closes its retirement.

use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::outbox_retire_plan_rules::{RetirementOriginIdentity, RetirementPlanLink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_debt_settlement_rules_spec.rs");

macro_rules! same_kind {
    ($stored:expr, $expected:expr) => {
        match ($stored, $expected) {
            (CompensationDebtKind::CredentialRevoke, CompensationDebtKind::CredentialRevoke)
            | (CompensationDebtKind::ChannelUnbind, CompensationDebtKind::ChannelUnbind)
            | (
                CompensationDebtKind::HomeStorageRelease,
                CompensationDebtKind::HomeStorageRelease,
            )
            | (CompensationDebtKind::PoolClaimCleanup, CompensationDebtKind::PoolClaimCleanup) => {
                true
            }
            _ => false,
        }
    };
}

// Rule — Only a settled row can close a debt.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures debt_is_settled_rule(status, settled)))]
pub fn debt_is_settled(status: OutboxStatus) -> bool {
    matches!(status, OutboxStatus::Settled)
}

// Rule — Two debts are of one kind only if the kinds are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_debt_kind_rule(stored, expected, same)))]
pub fn same_debt_kind(stored: CompensationDebtKind, expected: CompensationDebtKind) -> bool {
    same_kind!(stored, expected)
}

// Rule — A referenced row must carry the fence that the reference recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures debt_reference_fence_rule(stored, expected, same)))]
pub fn debt_reference_fence(stored: u64, expected: u64) -> bool {
    stored == expected
}

// Rule — Preemption evidence must name the guard's operation and the winning retirement, each with its fence.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures preemption_names_rule(stored_guard, guard, stored_retirement, retirement, exact)))]
pub fn preemption_names(
    stored_guard: RetirementPlanLink<'_>,
    guard: RetirementPlanLink<'_>,
    stored_retirement: RetirementPlanLink<'_>,
    retirement: RetirementPlanLink<'_>,
) -> bool {
    stored_guard.operation == guard.operation
        && stored_guard.fence == guard.fence
        && stored_retirement.operation == retirement.operation
        && stored_retirement.fence == retirement.fence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReservedDebt<'a> {
    pub kind: CompensationDebtKind,
    pub fence: u64,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

// Rule — A skipped fence is proved only by a historical debt of the same kind, fence, Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures reserved_debt_rule(native, stored, expected, proved)))]
pub fn reserved_debt(native: bool, stored: ReservedDebt<'_>, expected: ReservedDebt<'_>) -> bool {
    !native
        && same_kind!(stored.kind, expected.kind)
        && stored.fence == expected.fence
        && stored.sandbox == expected.sandbox
        && stored.owner == expected.owner
}

// Rule — Every fence from the first skipped one up to the retirement needs its own reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures reservations_complete_rule(distinct, first, retire, complete)))]
pub fn reservations_complete(distinct: usize, first: u64, retire: u64) -> bool {
    first <= retire && distinct as u64 == retire - first
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HomeFinality<'a> {
    pub evidence: &'a str,
    pub valid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ExternalEvidence<'a> {
    Home(Option<HomeFinality<'a>>),
    Other { reservation: bool, group: bool },
    Unpayable,
}

// Rule — A Home needs a valid finality under the settlement's evidence ID. Other debts must carry no Home finality.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures external_settlement_rule(settlement, evidence, valid)))]
pub fn external_settlement(settlement: &str, evidence: ExternalEvidence<'_>) -> bool {
    match evidence {
        ExternalEvidence::Home(Some(finality)) => finality.valid && finality.evidence == settlement,
        ExternalEvidence::Home(None) => false,
        ExternalEvidence::Other { reservation, group } => !reservation && !group,
        ExternalEvidence::Unpayable => false,
    }
}

// Rule — A guard without a request is closed by itself, or by a later retirement that is the asking one.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures undispatched_guard_settles_rule(kind, mint_guard, recorded, link, fence, retirement, settled)))]
pub fn undispatched_guard_settles(
    kind: CompensationDebtKind,
    mint_guard: bool,
    recorded: bool,
    link: Option<RetirementPlanLink<'_>>,
    fence: u64,
    retirement: Option<RetirementPlanLink<'_>>,
) -> bool {
    if !matches!(kind, CompensationDebtKind::CredentialRevoke) || !mint_guard || recorded {
        return false;
    }
    match (link, retirement) {
        (None, _) => true,
        (Some(link), None) => link.fence > fence,
        (Some(link), Some(retirement)) => {
            link.fence > fence
                && link.operation == retirement.operation
                && link.fence == retirement.fence
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DebtDestination<'a> {
    pub identity: RetirementOriginIdentity<'a>,
    pub link: RetirementPlanLink<'a>,
}

// Rule — A successor pays only for the retirement its guard recorded, and only for the same resource when one asks.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures debt_successor_rule(link, destination, retirement, named)))]
pub fn debt_successor(
    link: RetirementPlanLink<'_>,
    destination: DebtDestination<'_>,
    retirement: Option<DebtDestination<'_>>,
) -> bool {
    if destination.link.operation != link.operation || destination.link.fence != link.fence {
        return false;
    }
    let Some(retirement) = retirement else {
        return true;
    };
    use crate::outbox_retire_plan_rules::RetirementResourceKind::{Agent, Sandbox, Workspace};
    let same_kind = match (retirement.identity.kind, destination.identity.kind) {
        (Sandbox, Sandbox) | (Workspace, Workspace) | (Agent, Agent) => true,
        _ => false,
    };
    same_kind
        && retirement.link.operation == link.operation
        && retirement.link.fence == link.fence
        && retirement.identity.resource == destination.identity.resource
        && retirement.identity.owner == destination.identity.owner
        && retirement.identity.sandbox == destination.identity.sandbox
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NoEffectClaim<'a> {
    pub kind: CompensationDebtKind,
    pub evidence: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub link: RetirementPlanLink<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoEffectProof {
    Missing,
    Proved,
    Unresolved,
}

// Rule — A group without debts needs exactly one proof of its kind, and that proof must name this retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures no_effect_proof_rule(stored@, expected, result)))]
pub fn no_effect_proof(stored: &[NoEffectClaim<'_>], expected: NoEffectClaim<'_>) -> NoEffectProof {
    let mut only: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= stored.len(),
        match only {
            None => forall|i: int| 0 <= i < index ==> (#[trigger] stored@[i]).kind != expected.kind,
            Some(at) => at < index && stored@[at as int].kind == expected.kind
                && forall|i: int| 0 <= i < index && i != at ==> (#[trigger] stored@[i]).kind != expected.kind,
        },
        decreases stored.len() - index,
    ))]
    while index < stored.len() {
        if same_kind!(stored[index].kind, expected.kind) {
            if only.is_some() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let first = only.unwrap() as int;
                    assert(stored@[first].kind == expected.kind && stored@[index as int].kind == expected.kind);
                    assert forall|at: int| !(#[trigger] only_claim_of_kind(stored@, expected.kind, at)) by {
                        if at == first { assert(stored@[index as int].kind == expected.kind); }
                    }
                }
                return NoEffectProof::Unresolved;
            }
            only = Some(index);
        }
        index += 1;
    }
    let Some(only) = only else {
        return NoEffectProof::Missing;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(only_claim_of_kind(stored@, expected.kind, only as int));
        assert forall|at: int| #[trigger] only_claim_of_kind(stored@, expected.kind, at) implies at == only by {
            if at != only { assert(stored@[only as int].kind != expected.kind); }
        }
    }
    let claim = stored[only];
    if claim.evidence == expected.evidence
        && claim.owner == expected.owner
        && claim.sandbox == expected.sandbox
        && claim.link.operation == expected.link.operation
        && claim.link.fence == expected.link.fence
    {
        NoEffectProof::Proved
    } else {
        NoEffectProof::Unresolved
    }
}
