use super::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const LEASE_MILLIS: i64 = 5_000;

// Rule — Return the fixed execution budget of each numbered operation kind in seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_seconds_result(kind, result)))]
pub const fn budget_seconds(kind: MajorOpKind) -> u64 {
    use MajorOpKind::*;

    match kind {
        ClaimPreparedSandbox => 30,
        // Each path can require both fresh node placement and a container start.
        ProvisionSandbox | UpdateSandboxImage => 120,
        // A cold revival can spend 420s starting the pinned image before it
        // can verify the retained home and reopen the original conversations.
        ReviveSandbox => 480,
        CreateWorkspace | RemoveWorkspace => 180,
        StartAgent => 60,
        Turn => 5,
        StopAgent | RestartAgent | DeleteAgent => 45,
        PauseSandbox => 30,
        // The attempt can expire while durable cleanup continues to be owed.
        RetireSandbox => 30,
    }
}

// Rule — Advance a fence only when the successor fits in a signed durable fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_fence_result(previous, result)))]
pub fn next_fence(previous: u64) -> Option<u64> {
    if previous >= i64::MAX as u64 {
        return None;
    }
    Some(previous + 1)
}

// Rule — Return the expiry five seconds after the supplied sample if it fits in a signed millisecond timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_expiry_result(now_ms, result)))]
pub fn lease_expiry(now_ms: i64) -> Option<i64> {
    if now_ms > i64::MAX - LEASE_MILLIS {
        return None;
    }
    Some(now_ms + LEASE_MILLIS)
}

// Rule — Admit a new identity with nonempty IDs and a representable next fence, expiry and execution deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admission_terms_result(previous, op_id, kind, member, now_ms, result),
))]
pub fn admission_terms(
    previous: Option<(&str, u64)>,
    op_id: &str,
    kind: MajorOpKind,
    member: &str,
    now_ms: i64,
) -> Option<(u64, i64, i64)> {
    if op_id.is_empty() || member.is_empty() {
        return None;
    }
    let previous_fence = match previous {
        Some((previous_id, _)) if previous_id == op_id => return None,
        Some((_, fence)) => fence,
        None => 0,
    };
    let fence = next_fence(previous_fence)?;
    let budget_ms = budget_seconds(kind) as i64 * 1_000;
    let until_ms = lease_expiry(now_ms)?;
    if now_ms > i64::MAX - budget_ms {
        return None;
    }
    Some((fence, until_ms, now_ms + budget_ms))
}

// Rule — Renew before the incumbent expiry, with a representable expiry that does not shorten custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_expiry_result(previous_until_ms, now_ms, result)))]
pub fn renewed_expiry(previous_until_ms: i64, now_ms: i64) -> Option<i64> {
    let candidate = lease_expiry(now_ms)?;
    if now_ms >= previous_until_ms || candidate < previous_until_ms {
        return None;
    }
    Some(candidate)
}

// Rule — Advance custody for a distinct nonempty member, or for the nonempty incumbent at expiry, with a representable next fence and expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures custody_terms_result(owner, replacement, fence, until_ms, now_ms, result),
))]
pub fn custody_terms(
    owner: &str,
    replacement: Option<&str>,
    fence: u64,
    until_ms: i64,
    now_ms: i64,
) -> Option<(u64, i64)> {
    match replacement {
        Some(member) if member.is_empty() || member == owner => return None,
        None if now_ms < until_ms || owner.is_empty() => return None,
        _ => {}
    }
    let next = next_fence(fence)?;
    let expiry = lease_expiry(now_ms)?;
    Some((next, expiry))
}

/// Immutable fields compared when a background lease renewal is observed.
pub(super) type LeaseIdentity<'a> = (
    &'a str,
    MajorOpKind,
    u64,
    Option<u64>,
    &'a str,
    i64,
    OpExecPhase,
);

// Rule — Renewal preserves every retained field and may only extend expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures same_renewal_result(previous_until_ms, until_ms, earlier, current, result),
))]
pub fn same_renewal(
    previous_until_ms: i64,
    until_ms: i64,
    earlier: LeaseIdentity<'_>,
    current: LeaseIdentity<'_>,
) -> bool {
    previous_until_ms <= until_ms
        && earlier.0 == current.0
        && earlier.1 as u8 == current.1 as u8
        && earlier.2 == current.2
        && earlier.3 == current.3
        && earlier.4 == current.4
        && earlier.5 == current.5
        && earlier.6 as u8 == current.6 as u8
}

// Rule — Use the stored origin verbatim if present, otherwise use the current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_fence_result(admitted, current, result)))]
pub fn origin_fence(admitted: Option<u64>, current: u64) -> u64 {
    match admitted {
        Some(fence) => fence,
        None => current,
    }
}
