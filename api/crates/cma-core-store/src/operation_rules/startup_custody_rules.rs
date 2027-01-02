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

/// A claim or a renewal whose commit gave no answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WrittenStartup<'a, L, E> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub lease: L,
    pub receiver_epoch: E,
}

/// What the row of a startup must hold so that it shows the write. Beside these fields its lease must end after the clock of the server.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupPostimage<'a, L, E> {
    pub status: &'static str,
    pub row: WrittenStartup<'a, L, E>,
}

// Rule — Only the starting Agent with the written owner, parents, whole lease and receiver epoch shows that the write happened, and only while that lease is live.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures startup_postimage_rule(written, terms)))]
pub fn startup_postimage<L, E>(written: WrittenStartup<'_, L, E>) -> StartupPostimage<'_, L, E> {
    StartupPostimage {
        status: "starting",
        row: written,
    }
}

/// What is known of a startup whose commit gave no answer. `None` was not asked yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UnknownFacts<'a, V> {
    /// What the transaction would have returned.
    pub written: Option<&'a V>,
    /// Whether the primary shows exactly the written row.
    pub shown: Option<bool>,
    /// Whether this store has owned Agents.
    pub owned: bool,
    /// Whether the receiver of this task is still current.
    pub current: Option<bool>,
}

/// The next question after a commit without an answer, or the answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownStep<'a, V> {
    ReadPostimage(&'a V),
    AskReceiver,
    Accept(&'a V),
    /// The caller reports the error of the commit.
    Unknown,
}

// Rule — A commit without an answer counts only when it wrote something and the primary shows exactly that. With owned Agents the receiver must still be current too, and it is asked after the row was seen. Otherwise the error of the commit stands.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_unknown_step_rule(facts, step)))]
pub fn unknown_startup_step<'a, V>(facts: &UnknownFacts<'a, V>) -> UnknownStep<'a, V> {
    let Some(written) = facts.written else {
        return UnknownStep::Unknown;
    };
    match facts.shown {
        None => return UnknownStep::ReadPostimage(written),
        Some(false) => return UnknownStep::Unknown,
        Some(true) => {}
    }
    if !facts.owned {
        return UnknownStep::Accept(written);
    }
    match facts.current {
        None => UnknownStep::AskReceiver,
        Some(false) => UnknownStep::Unknown,
        Some(true) => UnknownStep::Accept(written),
    }
}
