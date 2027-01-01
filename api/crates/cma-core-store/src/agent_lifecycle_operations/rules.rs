//! Decide who may claim an Agent lifecycle operation, and which stored one answers a repeated request.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A claim can be taken over only when its fence is positive and its token is written from its own holder and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures lifecycle_takeover_claim_rule(fence, token, expected, names)))]
pub fn takeover_claim(fence: i64, token: &str, expected: &str) -> bool {
    fence > 0 && token == expected
}

// Rule — A token holds an operation only when it is a claim, is stored unchanged, and names the stored holder and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures lifecycle_held_rule(named, same_token, stored, held)))]
pub fn claim_held(
    named: Option<(&str, i64)>,
    same_token: bool,
    stored: Option<(&str, i64)>,
) -> bool {
    match (named, stored) {
        (Some((holder, fence)), Some((stored_holder, stored_fence))) => {
            same_token && stored_holder == holder && stored_fence == fence
        }
        _ => false,
    }
}

// Rule — An outer claim is sealed only when exactly its operation was written.
#[cfg_attr(verus_keep_ghost, verus_spec(sealed => ensures lifecycle_sealed_rule(matched, sealed)))]
pub fn claim_sealed(matched: u64) -> bool {
    matched == 1
}

/// The operations that one scan may claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimScope {
    /// Waiting for a connection of the user.
    Connection,
    /// Queued, or held by a claim that has ended.
    Work,
}

// Rule — The scan for connections claims only operations that wait for one; every other scan claims open work.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures lifecycle_scope_rule(connection_wait, scope)))]
pub fn claim_scope(connection_wait: bool) -> ClaimScope {
    if connection_wait {
        ClaimScope::Connection
    } else {
        ClaimScope::Work
    }
}

// Rule — The search for lost claims goes on only while a holder is left.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures lifecycle_holders_rule(holders, left)))]
pub fn holders_left(holders: usize) -> bool {
    holders > 0
}

// Rule — A member never takes a claim over from itself, nor one whose fence cannot be counted up.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures lifecycle_takeover_rule(holder, successor, fence, allowed)))]
pub fn takeover_allowed(holder: &str, successor: &str, fence: i64) -> bool {
    holder != successor && fence != i64::MAX
}

// Rule — A takeover is counted as applied only when it wrote the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures lifecycle_outcome_rule(claimed, outcome)))]
pub fn takeover_outcome(claimed: bool) -> &'static str {
    if claimed {
        "applied"
    } else {
        "superseded"
    }
}

// Rule — Only a named member may hold a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures lifecycle_member_rule(bytes, named)))]
pub fn claim_member(bytes: usize) -> bool {
    bytes > 0
}

/// Where the next fence is counted from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceSource {
    /// The fence of the claim that is replaced.
    Exact(i64),
    /// The larger one of the stored fence and the stored attempts.
    Imported,
}

// Rule — A takeover counts from the fence that it compared; any other claim counts from what the server stores.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures lifecycle_fence_rule(fence, source)))]
pub fn fence_source(fence: Option<i64>) -> FenceSource {
    match fence {
        Some(fence) => FenceSource::Exact(fence),
        None => FenceSource::Imported,
    }
}

// Rule — Only an operation of the current schema version is read.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures lifecycle_version_rule(version, current)))]
pub fn operation_version(version: i64) -> bool {
    version == 1
}

// Rule — A stored operation answers a request only when both digests are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures lifecycle_request_rule(saved, requested, same)))]
pub fn same_request(saved: &str, requested: &str) -> bool {
    saved == requested
}

/// No operation is visible for a scope that another request has won.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotVisible;

// Rule — The loser answers with the winner that it read, and is refused while there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures lifecycle_winner_rule(found, answer)))]
pub fn visible_winner<R>(found: Option<R>) -> Result<R, NotVisible> {
    match found {
        Some(winner) => Ok(winner),
        None => Err(NotVisible),
    }
}

/// The status that one part of a scan asks for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StatusTest {
    Is(&'static str),
    OneOf(&'static str, &'static str),
}

/// One part of a scan: a status, and the field of the time that must be due with it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ScopeTerm {
    pub status: StatusTest,
    pub due: &'static str,
}

// Rule — A wait for a connection is claimed once its retry is due. Queued work is claimed once its retry is due, and running or ready work once its lease has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures lifecycle_terms_rule(scope, terms)))]
pub fn scope_terms(scope: ClaimScope) -> (ScopeTerm, Option<ScopeTerm>) {
    match scope {
        ClaimScope::Connection => (
            ScopeTerm {
                status: StatusTest::Is("waiting_for_connection"),
                due: "retry_at",
            },
            None,
        ),
        ClaimScope::Work => (
            ScopeTerm {
                status: StatusTest::Is("queued"),
                due: "retry_at",
            },
            Some(ScopeTerm {
                status: StatusTest::OneOf("running", "ready"),
                due: "lease_expires_at",
            }),
        ),
    }
}

/// How the server compares one stored time with its clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DueTest {
    /// The BSON types of a time that was never set.
    pub unset: (&'static str, &'static str),
    /// The BSON type of a time that can be compared.
    pub time: &'static str,
    pub compare: &'static str,
    pub clock: &'static str,
}

// Rule — A time is due when it is missing or null, or when it is a single date that the server clock has reached.
#[cfg_attr(verus_keep_ghost, verus_spec(test => ensures lifecycle_due_rule(test)))]
pub fn due_test() -> DueTest {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("missing");
        reveal_strlit("null");
        reveal_strlit("date");
        reveal_strlit("array");
        assert("null"@[0] != "date"@[0]);
    }
    DueTest {
        unset: ("missing", "null"),
        time: "date",
        compare: "$lte",
        clock: "$$NOW",
    }
}

// Rule — Only running or ready work has a claim that another member can take over.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures lifecycle_held_status_rule(status, held)))]
pub fn held_status(status: &str) -> bool {
    status == "running" || status == "ready"
}

/// A stored claim that the search for lost ones has found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FoundClaim<'a> {
    pub schema_version: i64,
    pub status: &'a str,
    pub member_bound: bool,
    pub holder: Option<&'a str>,
    pub shard: Option<u16>,
}

// Rule — A claim is lost only on running or ready work of the current version, when it belongs to a member that is not known as live, in a served shard, or without a shard when the worker asks for those.
#[cfg_attr(verus_keep_ghost, verus_spec(lost => ensures lifecycle_lost_rule(found, live_members@, buckets@, include_unsharded, lost)))]
pub fn lost_claim(
    found: &FoundClaim<'_>,
    live_members: &[String],
    buckets: &[u16],
    include_unsharded: bool,
) -> bool {
    let Some(holder) = found.holder else {
        return false;
    };
    let mut member = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            member <= live_members.len(),
            forall |i: int| 0 <= i < member ==> (#[trigger] live_members@[i])@ != holder@,
        decreases live_members.len() - member,
    ))]
    while member < live_members.len() && live_members[member].as_str() != holder {
        member += 1;
    }
    if member < live_members.len() {
        return false;
    }
    if let Some(shard) = found.shard {
        let mut bucket = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                bucket <= buckets.len(),
                forall |i: int| 0 <= i < bucket ==> #[trigger] buckets@[i] != shard,
            decreases buckets.len() - bucket,
        ))]
        while bucket < buckets.len() && buckets[bucket] != shard {
            bucket += 1;
        }
        if bucket == buckets.len() {
            return false;
        }
    } else if !include_unsharded {
        return false;
    }
    operation_version(found.schema_version) && held_status(found.status) && found.member_bound
}

/// The claim of an ended member, as it was read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadClaim<'a> {
    pub status: &'a str,
    pub shard: Option<u16>,
    pub holder: &'a str,
    pub fence: i64,
    pub token: &'a str,
}

/// What the stored claim must still be when another member replaces it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimGuard<'a> {
    pub claim: ReadClaim<'a>,
    pub member_bound: bool,
}

// Rule — A claim is replaced only on running or ready work, while it still belongs to a member and each field is the one that was read.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures lifecycle_guard_rule(read, guard)))]
pub fn takeover_guard(read: ReadClaim<'_>) -> Option<ClaimGuard<'_>> {
    if !held_status(read.status) {
        return None;
    }
    Some(ClaimGuard {
        claim: read,
        member_bound: true,
    })
}

/// An observed operation with everything that must be unchanged when it is written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SnapshotGuard<'a, L> {
    pub status: &'a str,
    /// Without a value the stored field must still be without one.
    pub claim: Option<L>,
    pub token: Option<&'a str>,
}

// Rule — A write under an observed claim needs the same status, the same whole claim and the same token. What was absent must still be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures lifecycle_snapshot_rule(status, claim, token, guard)))]
pub fn snapshot_guard<'a, L>(
    status: &'a str,
    claim: Option<L>,
    token: Option<&'a str>,
) -> SnapshotGuard<'a, L> {
    SnapshotGuard {
        status,
        claim,
        token,
    }
}

/// What the next fence is counted from. The names are the stored counters as the server reads them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum PriorFence {
    Exact(i64),
    LargerOf(&'static str, &'static str),
}

/// How a claim counts the attempts and the fence of its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimStep {
    /// The status of a claimed operation.
    pub status: &'static str,
    /// What a missing counter stands for.
    pub missing: i64,
    /// The stored counter of the attempts.
    pub attempts: &'static str,
    pub attempts_by: i64,
    pub prior: PriorFence,
    pub fence_by: i64,
}

// Rule — A claim runs its operation and counts one attempt and one fence. A missing counter counts as zero. The fence goes on from the compared one, or from the larger one of the stored fence and the stored attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures lifecycle_step_rule(source, step)))]
pub fn claim_step(source: FenceSource) -> ClaimStep {
    ClaimStep {
        status: "running",
        missing: 0,
        attempts: "$attempts",
        attempts_by: 1,
        prior: match source {
            FenceSource::Exact(fence) => PriorFence::Exact(fence),
            FenceSource::Imported => PriorFence::LargerOf("$op_lease.op_fence", "$attempts"),
        },
        fence_by: 1,
    }
}
