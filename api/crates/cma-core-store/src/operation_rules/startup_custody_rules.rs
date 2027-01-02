//! Decide which step follows while a transaction holds or renews the lease of a startup.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_custody_rules_spec.rs");

/// What a transaction has seen of a claimed startup. `None` was not asked yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldFacts<'a, C, P, L> {
    /// Whether the Agent still has the fence of the claim.
    pub fence: Option<bool>,
    /// The stored Agent, when it is still the claimed one.
    pub claim: Option<Option<&'a C>>,
    /// The stored parents, when they are still the claimed ones.
    pub parents: Option<Option<&'a P>>,
    /// Whether the receiver of the claim is still served.
    pub receiver: Option<bool>,
    /// Whether the member that renews holds exactly the stored lease. `None`: the startup only reads.
    pub incumbent: Option<bool>,
    pub parents_pinned: Option<bool>,
    /// The lease that the lease rule gives at the time of the server, the stored or the renewed one.
    pub lease: Option<Option<&'a L>>,
    pub claim_pinned: Option<bool>,
    /// Whether the new end of the lease was written.
    pub written: Option<bool>,
}

/// The next read or write of a transaction that holds a startup, or its answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldStep<'a, C, P, L> {
    CheckFence,
    ReadClaim,
    ReadParents(&'a C),
    FenceReceiver(&'a C),
    PinParents(&'a P),
    /// Ask the lease rule with the time of the server.
    JudgeLease(&'a C),
    PinClaim(&'a C),
    WriteLease(&'a L),
    /// The stored lease stands. Nothing is committed.
    Held(&'a L),
    /// The new lease is written. The caller commits.
    Renewed(&'a L),
    Refused,
}

// Rule — A startup is held after its fence, its claim, its parents and its receiver are confirmed, in this order, while its lease is live. Only the exact incumbent renews: it pins the parents, asks for the new lease, pins the claim and writes, in this order. The first refusal ends the transaction without a commit.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_hold_step_rule(facts, step)))]
pub fn hold_step<'a, C, P, L>(facts: &HoldFacts<'a, C, P, L>) -> HoldStep<'a, C, P, L> {
    match facts.fence {
        None => return HoldStep::CheckFence,
        Some(false) => return HoldStep::Refused,
        Some(true) => {}
    }
    let claim = match facts.claim {
        None => return HoldStep::ReadClaim,
        Some(None) => return HoldStep::Refused,
        Some(Some(claim)) => claim,
    };
    let parents = match facts.parents {
        None => return HoldStep::ReadParents(claim),
        Some(None) => return HoldStep::Refused,
        Some(Some(parents)) => parents,
    };
    match facts.receiver {
        None => return HoldStep::FenceReceiver(claim),
        Some(false) => return HoldStep::Refused,
        Some(true) => {}
    }
    let renews = match facts.incumbent {
        None => false,
        Some(false) => return HoldStep::Refused,
        Some(true) => true,
    };
    if renews {
        match facts.parents_pinned {
            None => return HoldStep::PinParents(parents),
            Some(false) => return HoldStep::Refused,
            Some(true) => {}
        }
    }
    let lease = match facts.lease {
        None => return HoldStep::JudgeLease(claim),
        Some(None) => return HoldStep::Refused,
        Some(Some(lease)) => lease,
    };
    if !renews {
        return HoldStep::Held(lease);
    }
    match facts.claim_pinned {
        None => return HoldStep::PinClaim(claim),
        Some(false) => return HoldStep::Refused,
        Some(true) => {}
    }
    match facts.written {
        None => HoldStep::WriteLease(lease),
        Some(false) => HoldStep::Refused,
        Some(true) => HoldStep::Renewed(lease),
    }
}

// Rule — A startup has its parents only when the Sandbox, the Workspace and the Worktree were all found.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures startup_parents_found_rule(sandbox, workspace, worktree, found)))]
pub fn parents_found<S, W, T>(
    sandbox: Option<S>,
    workspace: Option<W>,
    worktree: Option<T>,
) -> Option<(S, W, T)> {
    match (sandbox, workspace, worktree) {
        (Some(sandbox), Some(workspace), Some(worktree)) => Some((sandbox, workspace, worktree)),
        _ => None,
    }
}

/// The next question about the receiver of a startup, or the answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverStep<'a, F, A> {
    /// Fence the owner of the Agent in the transaction, with this function.
    FenceOwner(F, &'a A),
    /// Ask once more whether the receiver is served, after the fence.
    AskAgain(&'a A),
    Answer(bool),
}

// Rule — Without owned Agents the claim must name no receiver. With them, the served receiver must be the named one, its owner fence must hold, and it must still be served after that fence.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_receiver_step_rule(owner, served, named, fenced, still_served, step)))]
pub fn receiver_step<F, A>(
    owner: Option<F>,
    served: Option<&A>,
    named: bool,
    fenced: Option<bool>,
    still_served: Option<bool>,
) -> ReceiverStep<'_, F, A> {
    let Some(owner) = owner else {
        return ReceiverStep::Answer(named);
    };
    let Some(served) = served else {
        return ReceiverStep::Answer(false);
    };
    if !named {
        return ReceiverStep::Answer(false);
    }
    match fenced {
        None => ReceiverStep::FenceOwner(owner, served),
        Some(false) => ReceiverStep::Answer(false),
        Some(true) => match still_served {
            None => ReceiverStep::AskAgain(served),
            Some(still) => ReceiverStep::Answer(still),
        },
    }
}
