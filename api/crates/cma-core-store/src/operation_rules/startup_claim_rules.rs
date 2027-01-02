//! Decide who may claim a starting Agent, in which order that is checked, and which lease it gets.

use cma_sandbox_domain::{lease::MajorOpKind, status::WorktreeStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_claim_rules_spec.rs");

/// The stored operation of a starting Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredStartup<'a> {
    pub kind: MajorOpKind,
    pub id: &'a str,
    pub owner: &'a str,
    pub until_ms: i64,
}

/// Whether a stored startup is open to another claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimAccess {
    Refused,
    /// Its lease has ended.
    Expired,
    /// Its lease is live. Only the end of its member opens it.
    EndedMember,
}

/// Who held the startup before this claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimCustody {
    /// No member held it yet.
    First,
    /// No member held it yet, because its Workspace was still preparing.
    Waited,
    Own,
    Other,
}

/// The lease that admission stored for a startup without a member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UnclaimedLease {
    pub fence: u64,
    pub origin: u64,
    pub phase: OpExecPhase,
    pub deadline_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignRefusal {
    NotAdmitted,
    Lease,
    Deadline,
}

/// What a member holds when it looks for a startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimScope<'a> {
    /// Whether the placement rule admits the candidate.
    pub placed: bool,
    pub protocol: u32,
    pub member: &'a str,
    /// The member of the manager in this process, when there is one.
    pub local: Option<&'a str>,
}

// Rule — A member looks for a startup only inside its placement, with the current protocol, under a name that is neither empty nor the one of an unclaimed startup, and only as the manager of this process when there is one.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures startup_scope_rule(scope, protocol, unclaimed, admitted)))]
pub fn claim_scope_admits(scope: &ClaimScope<'_>, protocol: u32, unclaimed: &str) -> bool {
    if !scope.placed || scope.protocol != protocol {
        return false;
    }
    if scope.member == "" || scope.member == unclaimed {
        return false;
    }
    match scope.local {
        None => true,
        Some(local) => local == scope.member,
    }
}

// Rule — Only a named Start can be claimed: after its lease, or while another named member holds it that must have ended.
#[cfg_attr(verus_keep_ghost, verus_spec(access => ensures startup_access_rule(startup, now_ms, member, unclaimed, access)))]
pub fn claim_access(
    startup: &StoredStartup<'_>,
    now_ms: i64,
    member: &str,
    unclaimed: &str,
) -> ClaimAccess {
    if !matches!(startup.kind, MajorOpKind::StartAgent) || startup.id == "" {
        ClaimAccess::Refused
    } else if startup.until_ms <= now_ms {
        ClaimAccess::Expired
    } else if startup.owner == member || startup.owner == unclaimed || startup.owner == "" {
        ClaimAccess::Refused
    } else {
        ClaimAccess::EndedMember
    }
}

// Rule — An unclaimed startup waited for its Workspace exactly while its Worktree has no base commit. Every other one was held by the asking member or by another one.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures startup_holder_rule(owner, member, unclaimed, base_commit, custody)))]
pub fn claim_custody(
    owner: &str,
    member: &str,
    unclaimed: &str,
    base_commit: &str,
) -> ClaimCustody {
    if owner == unclaimed {
        if base_commit == "" {
            ClaimCustody::Waited
        } else {
            ClaimCustody::First
        }
    } else if owner == member {
        ClaimCustody::Own
    } else {
        ClaimCustody::Other
    }
}

// Rule — A named retry claims only an Agent that never touched a runtime, in a Worktree without a base commit.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures startup_retry_rule(retry, untouched, base_commit, admitted)))]
pub fn retry_admitted(retry: bool, untouched: bool, base_commit: &str) -> bool {
    !retry || (untouched && base_commit == "")
}

// Rule — A startup with a first command is claimed only while that command still waits.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures first_startup_command_rule(has_command, pending, waits)))]
pub fn first_command_waits(has_command: bool, pending: bool) -> bool {
    !has_command || pending
}

// Rule — Only a Worktree that is still creating belongs to a startup without a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(unstarted => ensures unstarted_worktree_rule(status, unstarted)))]
pub fn worktree_unstarted(status: WorktreeStatus) -> bool {
    matches!(status, WorktreeStatus::Creating)
}

// Rule — Only an admitted running startup with its first fence is assigned. Its lease begins now. Its deadline stays, or begins now with the budget of a startup that waited.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures assigned_terms_rule(lease, now_ms, duration_ms, budget_ms, terms)))]
pub fn assigned_terms(
    lease: &UnclaimedLease,
    now_ms: i64,
    duration_ms: i64,
    budget_ms: Option<i64>,
) -> Result<(i64, i64), AssignRefusal> {
    if lease.fence == 0
        || lease.fence != lease.origin
        || !matches!(lease.phase, OpExecPhase::Executing)
    {
        return Err(AssignRefusal::NotAdmitted);
    }
    let until_ms = match now_ms.checked_add(duration_ms) {
        Some(until_ms) => until_ms,
        None => return Err(AssignRefusal::Lease),
    };
    match budget_ms {
        None => Ok((until_ms, lease.deadline_ms)),
        Some(budget_ms) => match now_ms.checked_add(budget_ms) {
            Some(deadline_ms) => Ok((until_ms, deadline_ms)),
            None => Err(AssignRefusal::Deadline),
        },
    }
}

/// The startup that a member asks for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AskedClaim<'a> {
    pub agent: &'a str,
    pub sandbox: &'a str,
    pub shard: u16,
    /// The shards that the member serves.
    pub served: &'a [u16],
    pub member: &'a str,
    pub now: &'a str,
    pub retry_revision: Option<u64>,
}

/// What the row of a startup must hold when it is read, and again when its claim is counted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DueTerms<'a> {
    pub agent: &'a str,
    pub sandbox: &'a str,
    pub shard: u16,
    pub served: &'a [u16],
    pub status: &'static str,
    pub kind: &'static str,
    /// The fields of a cleanup. Both must be missing.
    pub cleanups: (&'static str, &'static str),
    /// The ready time must not be after this text, and its date not after the server clock.
    pub ready_by: &'a str,
    /// Under these owners only the end of the lease opens the row.
    pub closed_owners: (&'a str, &'a str),
    pub revision: Option<u64>,
}

// Rule — A startup is due for exactly the asked Agent in its Sandbox and a served shard: starting, without a cleanup, ready by both clocks, and with a lease that has ended or belongs to another named member. A retry also names the revision that it saw.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures startup_due_rule(asked, unclaimed, terms)))]
pub fn due_terms<'a>(asked: &AskedClaim<'a>, unclaimed: &'a str) -> DueTerms<'a> {
    DueTerms {
        agent: asked.agent,
        sandbox: asked.sandbox,
        shard: asked.shard,
        served: asked.served,
        status: "starting",
        kind: "start_agent",
        cleanups: (
            "owned_workspace_cleanup_admission_v1",
            "channel_reuse_cleanup_execution",
        ),
        ready_by: asked.now,
        closed_owners: (asked.member, unclaimed),
        revision: asked.retry_revision,
    }
}

/// The observation under which a claim is counted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupPin<'a, L> {
    pub agent: &'a str,
    pub status: &'static str,
    pub fence: u64,
    pub revision: i64,
    pub lease: L,
    /// How much the counter of the claims grows.
    pub counted: i64,
}

// Rule — A claim is counted once, and only on the starting Agent whose fence, revision and whole lease were read.
#[cfg_attr(verus_keep_ghost, verus_spec(pin => ensures startup_claim_pin_rule(agent, fence, revision, lease, pin)))]
pub fn startup_pin<L>(agent: &str, fence: u64, revision: i64, lease: L) -> StartupPin<'_, L> {
    StartupPin {
        agent,
        status: "starting",
        fence,
        revision,
        lease,
        counted: 1,
    }
}

/// The lease that a claim writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseChange {
    /// The same member takes its ended lease again, with the next fence.
    Reacquire,
    /// This member takes the lease of another one, with the next fence.
    TakeOver,
    /// The first member gets the admitted lease with these ends.
    Assign { until_ms: i64, deadline_ms: i64 },
}

// Rule — A held startup keeps its operation under the next fence. An unclaimed one gets its first lease now, and a startup that waited for its Workspace gets its whole budget from now on too.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures startup_lease_change_rule(custody, lease, now_ms, duration_ms, budget_ms, change)))]
pub fn lease_change(
    custody: ClaimCustody,
    lease: &UnclaimedLease,
    now_ms: i64,
    duration_ms: i64,
    budget_ms: i64,
) -> Result<LeaseChange, AssignRefusal> {
    let budget = match custody {
        ClaimCustody::Own => return Ok(LeaseChange::Reacquire),
        ClaimCustody::Other => return Ok(LeaseChange::TakeOver),
        ClaimCustody::First => None,
        ClaimCustody::Waited => Some(budget_ms),
    };
    match assigned_terms(lease, now_ms, duration_ms, budget) {
        Ok((until_ms, deadline_ms)) => Ok(LeaseChange::Assign {
            until_ms,
            deadline_ms,
        }),
        Err(refusal) => Err(refusal),
    }
}

// Rule — A later attempt continues only with the lease that the first one saw, before its deadline. A startup that waited for its Workspace has no deadline yet.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures startup_first_observation_rule(first, custody, now_ms, stands)))]
pub fn observation_stands(first: Option<(bool, i64)>, custody: ClaimCustody, now_ms: i64) -> bool {
    match first {
        None => true,
        Some((same_lease, deadline_ms)) => {
            same_lease && (matches!(custody, ClaimCustody::Waited) || now_ms < deadline_ms)
        }
    }
}

/// What a claim has seen so far. `None` was not asked yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimFacts<'a, R, P, C, L, F> {
    /// The due row of the startup.
    pub startup: Option<Option<&'a R>>,
    /// Who may claim that row, and who held it. Both are asked only once the row is there.
    pub access: ClaimAccess,
    pub custody: ClaimCustody,
    /// Whether the member of a live lease has ended.
    pub member_ended: Option<bool>,
    pub parents: Option<Option<&'a P>>,
    /// Whether this is still the startup that the first attempt saw.
    pub observed: Option<bool>,
    pub retry_admitted: bool,
    /// The first command of the Agent, and whether it lets the claim go on.
    pub first_command: Option<(&'a C, bool)>,
    /// Whether the receiver of this member is served.
    pub receiver: Option<bool>,
    pub worktree_unstarted: bool,
    pub parents_pinned: Option<bool>,
    pub claim_pinned: Option<bool>,
    pub lease: Option<&'a L>,
    /// How the park of a failed inspection is asked, where such Agents are parked.
    pub park: Option<F>,
    /// Whether the park lets the claim go on.
    pub past_park: Option<bool>,
    /// Whether the write names the owner for which the park answered.
    pub owner_named: bool,
    pub written: Option<bool>,
}

/// The next read or write of a claim, or its answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimStep<'a, R, P, C, L, F> {
    ReadStartup,
    /// Ask whether the member of the live lease has ended.
    ReadMember(&'a R),
    ReadParents(&'a R),
    /// Compare with the first attempt, or remember this one as the first.
    Observe(&'a R, &'a P),
    ReadFirstCommand(&'a R),
    FenceReceiver(&'a R),
    PinParents(&'a P),
    PinClaim(&'a R),
    ChangeLease(&'a R),
    ReadPark(F, &'a R, &'a P, &'a L),
    NameOwner(&'a R),
    /// Name the first member below the fence of the admission.
    AssignMember(&'a R, &'a L),
    /// Replace the lease of an earlier member by one with a later fence.
    ReplaceLease(&'a R, &'a L),
    Claimed(&'a R, &'a P, &'a C, &'a L),
    Refused,
}

// Rule — A startup is claimed in one order: its due row, the end of a live member, its parents, the first observation, the retry, its first command, the receiver, an unstarted Worktree, the pins of the parents and of the claim, the lease, the park with its owner, and last the one write for its custody. The first refusal ends the claim without a later step.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_claim_step_rule(facts, step)))]
pub fn claim_step<'a, R, P, C, L, F: Copy>(
    facts: &ClaimFacts<'a, R, P, C, L, F>,
) -> ClaimStep<'a, R, P, C, L, F> {
    let startup = match facts.startup {
        None => return ClaimStep::ReadStartup,
        Some(None) => return ClaimStep::Refused,
        Some(Some(startup)) => startup,
    };
    match facts.access {
        ClaimAccess::Refused => return ClaimStep::Refused,
        ClaimAccess::Expired => {}
        ClaimAccess::EndedMember => match facts.member_ended {
            None => return ClaimStep::ReadMember(startup),
            Some(false) => return ClaimStep::Refused,
            Some(true) => {}
        },
    }
    let parents = match facts.parents {
        None => return ClaimStep::ReadParents(startup),
        Some(None) => return ClaimStep::Refused,
        Some(Some(parents)) => parents,
    };
    match facts.observed {
        None => return ClaimStep::Observe(startup, parents),
        Some(false) => return ClaimStep::Refused,
        Some(true) => {}
    }
    if !facts.retry_admitted {
        return ClaimStep::Refused;
    }
    let command = match facts.first_command {
        None => return ClaimStep::ReadFirstCommand(startup),
        Some((_, false)) => return ClaimStep::Refused,
        Some((command, true)) => command,
    };
    match facts.receiver {
        None => return ClaimStep::FenceReceiver(startup),
        Some(false) => return ClaimStep::Refused,
        Some(true) => {}
    }
    if !facts.worktree_unstarted {
        return ClaimStep::Refused;
    }
    match facts.parents_pinned {
        None => return ClaimStep::PinParents(parents),
        Some(false) => return ClaimStep::Refused,
        Some(true) => {}
    }
    match facts.claim_pinned {
        None => return ClaimStep::PinClaim(startup),
        Some(false) => return ClaimStep::Refused,
        Some(true) => {}
    }
    let Some(lease) = facts.lease else {
        return ClaimStep::ChangeLease(startup);
    };
    if let Some(park) = facts.park {
        match facts.past_park {
            None => return ClaimStep::ReadPark(park, startup, parents, lease),
            Some(false) => return ClaimStep::Refused,
            Some(true) => {}
        }
        if !facts.owner_named {
            return ClaimStep::NameOwner(startup);
        }
    }
    match facts.written {
        Some(true) => ClaimStep::Claimed(startup, parents, command, lease),
        Some(false) => ClaimStep::Refused,
        None => match facts.custody {
            ClaimCustody::First | ClaimCustody::Waited => ClaimStep::AssignMember(startup, lease),
            ClaimCustody::Own | ClaimCustody::Other => ClaimStep::ReplaceLease(startup, lease),
        },
    }
}
