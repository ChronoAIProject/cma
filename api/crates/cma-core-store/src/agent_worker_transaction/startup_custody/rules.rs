//! Decide who holds a starting Agent, and until when.

use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What must still be ahead while a startup is held.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyClock {
    UntilDeadline,
    LeaseOnly,
}

/// The stored form of a receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredEpoch {
    Absent,
    Null,
    Number(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyStep {
    Keep,
    Renew,
    Refuse,
}

// Rule — Only a Start is held. While it runs its deadline must be ahead. Its recovery needs only the lease, in any phase.
#[cfg_attr(verus_keep_ghost, verus_spec(clock => ensures custody_clock_rule(kind, phase, recovery, clock)))]
pub fn custody_clock(
    kind: MajorOpKind,
    phase: OpExecPhase,
    recovery: bool,
) -> Option<CustodyClock> {
    if !matches!(kind, MajorOpKind::StartAgent) {
        None
    } else if recovery {
        Some(CustodyClock::LeaseOnly)
    } else if matches!(phase, OpExecPhase::Executing) {
        Some(CustodyClock::UntilDeadline)
    } else {
        None
    }
}

// Rule — A receiver is the claimed one with the same number, or when both store that there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures startup_epoch_rule(stored, claimed, same)))]
pub fn same_receiver(stored: StoredEpoch, claimed: StoredEpoch) -> bool {
    match (stored, claimed) {
        (StoredEpoch::Null, StoredEpoch::Null) => true,
        (StoredEpoch::Number(stored), StoredEpoch::Number(claimed)) => stored == claimed,
        _ => false,
    }
}

// Rule — A startup is still the claimed one only with the same operation and the same receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures startup_claimed_rule(same_operation, stored, claimed, held)))]
pub fn startup_claimed(same_operation: bool, stored: StoredEpoch, claimed: StoredEpoch) -> bool {
    same_operation && same_receiver(stored, claimed)
}

// Rule — A startup keeps its claim only below the same parents, in the Worktree that it claimed.
#[cfg_attr(verus_keep_ghost, verus_spec(claimed =>
    requires
        same.requires((held, claimed_worktree)),
        same_parents ==> crate::rules::answers_once_for(same, held, claimed_worktree),
    ensures claimed_parents_rule(same_parents, held, claimed_worktree, same, claimed),
))]
pub fn claimed_parents<W>(
    same_parents: bool,
    held: &W,
    claimed_worktree: &W,
    same: impl FnOnce(&W, &W) -> bool,
) -> bool {
    same_parents && same(held, claimed_worktree)
}

// Rule — A read keeps the stored lease. Only its incumbent renews it, and every other member is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires
        incumbent matches Some(incumbent) ==> same.requires((stored, incumbent)),
        incumbent matches Some(incumbent) ==> crate::rules::answers_once_for(same, stored, incumbent),
    ensures custody_step_rule(stored, incumbent, same, step),
))]
pub fn custody_step<L>(
    stored: &L,
    incumbent: Option<&L>,
    same: impl FnOnce(&L, &L) -> bool,
) -> CustodyStep {
    match incumbent {
        None => CustodyStep::Keep,
        Some(incumbent) => {
            if same(stored, incumbent) {
                CustodyStep::Renew
            } else {
                CustodyStep::Refuse
            }
        }
    }
}

// Rule — A lease without an answer is held only when it is stored, and its receiver is still served where Agents are owned.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires
        served.requires(()),
        stored && owned ==> crate::rules::answers_once(served),
    ensures lease_confirmation_rule(stored, owned, served, confirmed),
))]
pub fn lease_confirmed(stored: bool, owned: bool, served: impl FnOnce() -> bool) -> bool {
    stored && (!owned || served())
}

// Rule — Only a renewed lease is committed. A read and a refused renewal leave nothing to commit.
#[cfg_attr(verus_keep_ghost, verus_spec(commits => ensures custody_commit_rule(held, renews, commits)))]
pub fn renewal_committed(held: bool, renews: bool) -> bool {
    held && renews
}

/// The identity, parents, receiver kind and whole lease of one startup row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Postimage<'a, L> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub epoch: StoredEpoch,
    pub lease: &'a L,
}

// Rule — An unanswered startup write confirms only its own starting Agent under its original parents, exact receiver and live whole lease.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires
        same.requires((stored.lease, expected.lease)),
        crate::rules::answers_once_for(same, stored.lease, expected.lease),
    ensures startup_postimage_rule(stored, expected, status, times, same, confirmed),
))]
pub fn postimage_still_live<L>(
    stored: &Postimage<'_, L>,
    expected: &Postimage<'_, L>,
    status: &str,
    times: Option<(i64, i64)>,
    same: impl FnOnce(&L, &L) -> bool,
) -> bool {
    let Some((until, now)) = times else {
        return false;
    };
    status == "starting"
        && until > now
        && stored.agent == expected.agent
        && stored.owner == expected.owner
        && stored.sandbox == expected.sandbox
        && stored.workspace == expected.workspace
        && stored.worktree == expected.worktree
        && same_receiver(stored.epoch, expected.epoch)
        && same(stored.lease, expected.lease)
}
