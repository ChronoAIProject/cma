//! When the retained original of an archived Sandbox allows its release.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("original_rules_spec.rs");

/// The fields that bind an archive to one request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveBinding<'a> {
    pub operation: &'a str,
    pub plan: &'a str,
    pub source: &'a str,
    pub exclusion: &'a str,
    pub sandbox: &'a str,
}

// Rule — An archive belongs to a request only with all five equal fields and the exact bytes of that request.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures archive_original_bound_rule(stored, wanted, request_kept, bound)))]
pub fn archive_original_bound(
    stored: ArchiveBinding<'_>,
    wanted: ArchiveBinding<'_>,
    request_kept: bool,
) -> bool {
    stored.operation == wanted.operation
        && stored.plan == wanted.plan
        && stored.source == wanted.source
        && stored.exclusion == wanted.exclusion
        && stored.sandbox == wanted.sandbox
        && request_kept
}

// Rule — While an archive is unfinished, its record is the admitted one, exactly one revision after the request.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures archive_admission_unchanged_rule(expected, revision, admitted, record, unchanged)))]
pub fn archive_admission_unchanged(
    expected: u64,
    revision: u64,
    admitted: &str,
    record: &str,
) -> bool {
    expected < u64::MAX && revision == expected + 1 && record == admitted
}

// Rule — Only a running retirement with a fence, whose owner slot is released, may change an archive.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures archive_fence_held_rule(kind, phase, fence, slot_released, held)))]
pub fn archive_fence_held(
    kind: MajorOpKind,
    phase: OpExecPhase,
    fence: u64,
    slot_released: Option<bool>,
) -> Option<u64> {
    if matches!(kind, MajorOpKind::RetireSandbox)
        && matches!(phase, OpExecPhase::Executing)
        && fence > 0
        && matches!(slot_released, Some(true))
    {
        Some(fence)
    } else {
        None
    }
}

// Rule — The original source is that of the requested Sandbox and of its present owner.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures archive_source_owned_rule(stored, sandbox, same_owner, owned)))]
pub fn archive_source_owned(stored: Option<&str>, sandbox: &str, same_owner: bool) -> bool {
    match stored {
        Some(stored) => stored == sandbox && same_owner,
        None => false,
    }
}

// Rule — A leased original continues in the present lease only as the same operation with the same first fence.
#[cfg_attr(verus_keep_ghost, verus_spec(continued => ensures archive_lease_continued_rule(held, admitted, current, continued)))]
pub fn archive_lease_continued(held: bool, admitted: (&str, u64), current: (&str, u64)) -> bool {
    held && admitted.0 == current.0 && admitted.1 == current.1
}

/// What an original without a lease shows about its retirement. Each pair is the stored and the wanted value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchiveIntent<'a> {
    pub status: SandboxStatus,
    /// The status that the stored event names.
    pub to: Option<SandboxStatus>,
    pub revisions: (u64, u64),
    pub homes: (&'a str, &'a str),
    pub intents: (&'a str, &'a str),
    pub sandboxes: (&'a str, &'a str),
}

// Rule — An original without a lease needs the exact event that started the retirement of this Sandbox, at the requested revision and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures archive_intent_accepted_rule(intent, accepted)))]
pub fn archive_intent_accepted(intent: ArchiveIntent<'_>) -> bool {
    matches!(intent.status, SandboxStatus::Retiring)
        && matches!(intent.to, Some(SandboxStatus::Retiring))
        && intent.revisions.0 == intent.revisions.1
        && intent.homes.0 == intent.homes.1
        && intent.intents.0 == intent.intents.1
        && intent.sandboxes.0 == intent.sandboxes.1
}

/// The time in which an archive may be released, as comparisons with the database clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchiveReleaseWindow<T> {
    /// Compares `from` with the clock.
    pub opened: &'static str,
    pub from: T,
    /// Compares the clock with `until`.
    pub open: &'static str,
    pub until: T,
}

// Rule — A release is open from its first instant up to, but not at, its last.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures archive_release_window_rule(qualified, expires, window)))]
pub fn archive_release_window<T>(qualified: T, expires: T) -> ArchiveReleaseWindow<T> {
    ArchiveReleaseWindow {
        opened: "$lte",
        from: qualified,
        open: "$lt",
        until: expires,
    }
}

// Rule — A second becomes exactly a thousand milliseconds, or no time at all beyond the range of the database.
#[cfg_attr(verus_keep_ghost, verus_spec(millis => ensures archive_release_millis_rule(seconds, millis)))]
pub fn archive_release_millis(seconds: u64) -> Option<i64> {
    if seconds <= 9_223_372_036_854_775 {
        Some(seconds as i64 * 1_000)
    } else {
        None
    }
}
