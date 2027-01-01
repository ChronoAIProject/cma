//! Decide who may claim a starting Agent, and which lease it gets.

use crate::agent_worker_store::skill_claim::rules::{member_accepted, ClaimMember};
use cma_kit_mongo::guarded::PreemptionOutcome;
use cma_sandbox_domain::{lease::MajorOpKind, status::WorktreeStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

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

// Rule — A candidate may be asked for only where its scope places it and by an accepted member.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures startup_candidate_rule(placed, asks, protocol, unclaimed, accepted)))]
pub fn candidate_accepted(
    placed: bool,
    asks: &ClaimMember<'_>,
    protocol: u32,
    unclaimed: &str,
) -> bool {
    placed && member_accepted(asks, protocol, unclaimed)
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

// Rule — A later attempt continues only with the lease of the first one, before its deadline. A startup that waited for its Workspace has no deadline yet.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires first matches Some((first, _)) ==> equal.requires((first, stored)) && crate::rules::answers_once_for(equal, first, stored),
    ensures startup_observation_rule(first, stored, custody, now_ms, equal, same),
))]
pub fn same_observation<L>(
    first: Option<(&L, i64)>,
    stored: &L,
    custody: ClaimCustody,
    now_ms: i64,
    equal: impl FnOnce(&L, &L) -> bool,
) -> bool {
    match first {
        None => true,
        Some((first, deadline_ms)) => {
            equal(first, stored)
                && (matches!(custody, ClaimCustody::Waited) || now_ms < deadline_ms)
        }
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

// Rule — A held startup is taken over only when the write stored the fence of the new lease.
#[cfg_attr(verus_keep_ghost, verus_spec(taken => ensures startup_preemption_rule(outcome, fence, taken)))]
pub fn preempted(outcome: PreemptionOutcome, fence: u64) -> bool {
    match outcome {
        PreemptionOutcome::Applied { fence: written } => written == fence,
        PreemptionOutcome::Superseded | PreemptionOutcome::StaleFence => false,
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
