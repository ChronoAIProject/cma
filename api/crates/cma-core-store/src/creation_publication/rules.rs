//! Pure decisions of the publication of one creation result.

use cma_kit_mongo::{
    guarded::{FenceCheck, TransitionOutcome},
    transactions::CommitResolution,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — The number of a claim starts behind the last colon after the word `claim:`. A token without that word or without another colon names no claim.
#[cfg_attr(verus_keep_ghost, verus_spec(split => ensures claim_split_rule(token@, split)))]
pub fn claim_split(token: &[u8]) -> Option<usize> {
    if token.len() < 6
        || token[0] != b'c'
        || token[1] != b'l'
        || token[2] != b'a'
        || token[3] != b'i'
        || token[4] != b'm'
        || token[5] != b':'
    {
        return None;
    }
    let mut index = token.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            6 <= index <= token.len(), claim_word(token@),
            forall |i: int| index <= i < token.len() ==> #[trigger] token@[i] != 58,
        decreases index
    ))]
    while index > 6 {
        index -= 1;
        if token[index] == b':' {
            return Some(index);
        }
    }
    None
}

/// Rule — Only a named holder with a number above zero has a fence.
#[cfg_attr(verus_keep_ghost, verus_spec(claimed => ensures claimed_fence_rule(holder, fence, claimed)))]
pub fn claimed_fence(holder: &str, fence: Option<i64>) -> Option<i64> {
    match fence {
        Some(fence) if !holder.is_empty() && fence > 0 => Some(fence),
        _ => None,
    }
}

/// The fixed fields that a live claim is matched with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveClaim<'a> {
    pub holder: &'a str,
    pub fence: i64,
    pub status: &'static str,
    /// The stored types of the fence. A double or a list does not count.
    pub fence_types: (&'static str, &'static str),
    pub expiry_type: &'static str,
    /// The clock that the expiry must be after.
    pub clock: &'static str,
}

/// Rule — A live claim is a running operation with this holder and fence and an expiry date after the clock of the database. A token without a claim has no plan.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures live_claim_plan_rule(claim, plan)))]
pub fn live_claim_plan(claim: Option<(&str, i64)>) -> Option<LiveClaim<'_>> {
    let (holder, fence) = claim?;
    Some(LiveClaim {
        holder,
        fence,
        status: "running",
        fence_types: ("int", "long"),
        expiry_type: "date",
        clock: "$$NOW",
    })
}

/// What is known about a claim after each step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimSeen {
    /// Only the token.
    Token,
    /// The fence that the operation stores.
    Fence(FenceCheck),
    /// The number of rows that the seal matched.
    Seal(u64),
}

/// Rule — A claim goes on only with the fence of its own token, a current stored fence and a seal of exactly one row. A stale fence keeps its name, and every other loss is superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures claim_proceeds_rule(named, seen, claim)))]
pub fn claim_proceeds(named: Option<u64>, seen: ClaimSeen) -> Result<u64, TransitionOutcome> {
    let fence = match named {
        Some(fence) => fence,
        None => return Err(TransitionOutcome::Superseded),
    };
    match seen {
        ClaimSeen::Token | ClaimSeen::Fence(FenceCheck::Current) | ClaimSeen::Seal(1) => Ok(fence),
        ClaimSeen::Fence(FenceCheck::StaleFence) => Err(TransitionOutcome::StaleFence),
        ClaimSeen::Fence(FenceCheck::Superseded) | ClaimSeen::Seal(_) => {
            Err(TransitionOutcome::Superseded)
        }
    }
}

/// Rule — Only an applied transition is committed.
#[cfg_attr(verus_keep_ghost, verus_spec(commit => ensures commits_outcome_rule(outcome, commit)))]
pub fn commits_outcome(outcome: TransitionOutcome) -> bool {
    matches!(outcome, TransitionOutcome::Applied)
}

/// Rule — Only a confirmed commit is a success. Every other result gives back its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures confirmed_commit_rule(resolution, confirmed)))]
pub fn confirmed_commit<E>(resolution: CommitResolution<E>) -> Result<(), E> {
    match resolution {
        CommitResolution::Committed => Ok(()),
        CommitResolution::Retry(error)
        | CommitResolution::Unknown(error)
        | CommitResolution::Failed(error) => Err(error),
    }
}

/// Where a Sandbox comes from. `Other` has no creation evidence of its own.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedOrigin<'a> {
    Manual,
    Lifecycle(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PublicationRoute<'a, F> {
    /// The admission has no creation evidence, so nothing is written.
    Nothing,
    Refused,
    /// Only the proof itself is written.
    Direct(F),
    /// The proof is written under the claim of its operation.
    Linked {
        fence: F,
        id: &'a str,
        token: &'a str,
    },
}

/// Rule — A creation without evidence publishes nothing and goes on. A manual Sandbox without a lifecycle lease publishes directly, and a lifecycle Sandbox only under the lease of its own operation. Everything else is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures publication_route_rule(fence, origin, lease, route)))]
pub fn publication_route<'a, F>(
    fence: Option<F>,
    origin: PublishedOrigin<'a>,
    lease: Option<(&'a str, &'a str)>,
) -> PublicationRoute<'a, F> {
    let fence = match fence {
        Some(fence) => fence,
        None => return PublicationRoute::Nothing,
    };
    match (origin, lease) {
        (PublishedOrigin::Manual, None) => PublicationRoute::Direct(fence),
        (PublishedOrigin::Lifecycle(operation), Some((id, token))) if operation == id => {
            PublicationRoute::Linked { fence, id, token }
        }
        _ => PublicationRoute::Refused,
    }
}

/// Rule — A settlement is tried four times.
#[cfg_attr(verus_keep_ghost, verus_spec(more => ensures settlement_attempt_rule(attempt, more)))]
pub fn settlement_attempt(attempt: u32) -> bool {
    attempt < 4
}

/// How one attempt ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SettlementEnd<W, E> {
    /// The operation or its proof no longer waits for a result.
    NotSettled,
    /// A write failed. The driver's label is absent for an error of the guarded write itself.
    Failed {
        transient: Option<bool>,
        error: W,
    },
    Sent(CommitResolution<E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettlementStep<W, E> {
    Again,
    NotSettled,
    Settled,
    /// A write failed for good.
    Refused(W),
    /// The commit failed and stored nothing.
    Unavailable(E),
    /// The commit has no known result.
    Unacknowledged(E),
}

/// Rule — Only a confirmed commit settles. A failure that the driver calls transient and a commit that can be repeated try again. A commit without a known result is never repeated, and every other failure keeps its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures settlement_step_rule(end, step)))]
pub fn settlement_step<W, E>(end: SettlementEnd<W, E>) -> SettlementStep<W, E> {
    match end {
        SettlementEnd::NotSettled => SettlementStep::NotSettled,
        SettlementEnd::Failed { transient, error } => match transient {
            Some(true) => SettlementStep::Again,
            _ => SettlementStep::Refused(error),
        },
        SettlementEnd::Sent(CommitResolution::Committed) => SettlementStep::Settled,
        SettlementEnd::Sent(CommitResolution::Retry(_)) => SettlementStep::Again,
        SettlementEnd::Sent(CommitResolution::Unknown(error)) => {
            SettlementStep::Unacknowledged(error)
        }
        SettlementEnd::Sent(CommitResolution::Failed(error)) => SettlementStep::Unavailable(error),
    }
}
