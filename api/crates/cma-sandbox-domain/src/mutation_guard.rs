//! Whether a stored Sandbox is still the one that an effect was authorized for.

use crate::lease::ActiveOpLease;
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_guard_spec.rs");

/// The stored values of a Sandbox that authorize an effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxCustody<'a, Runtime, Checkpoint> {
    pub id: &'a str,
    pub owner: &'a str,
    pub revision: u64,
    pub status: SandboxStatus,
    pub lease: Option<&'a ActiveOpLease>,
    pub runtime: Option<&'a Runtime>,
    pub background_checkpoint: Option<&'a Checkpoint>,
    pub checkpoint_high_water: u64,
}

// Rule — Two optional records are the same when both are absent, or when both are present and the given comparison of these two records says so.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
    ensures same_record_rule(left, right, equal, same),
))]
pub fn same_record<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    left: Option<&'a T>,
    right: Option<&'a T>,
    equal: Equal,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => equal(left, right),
        (None, None) => true,
        _ => false,
    }
}

// Rule — A lease is unchanged when neither side holds one, or when the current one differs from the captured one at most by a later expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures lease_unchanged_rule(captured, current, unchanged)))]
pub fn lease_unchanged(captured: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>) -> bool {
    match (captured, current) {
        (Some(captured), Some(current)) => current.renews(captured),
        (None, None) => true,
        _ => false,
    }
}

// Rule — A Sandbox still has the captured authority when its ID, owner, revision, status, runtime, background checkpoint and checkpoint high water are equal and its lease is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires
        forall |left: &'a Runtime, right: &'a Runtime| #[trigger] same_runtime.requires((left, right)),
        forall |left: &'a Checkpoint, right: &'a Checkpoint| #[trigger] same_checkpoint.requires((left, right)),
    ensures custody_unchanged_rule(captured, current, same_runtime, same_checkpoint, unchanged),
))]
pub fn custody_unchanged<'a, Runtime, Checkpoint, SameRuntime, SameCheckpoint>(
    captured: &SandboxCustody<'a, Runtime, Checkpoint>,
    current: &SandboxCustody<'a, Runtime, Checkpoint>,
    same_runtime: SameRuntime,
    same_checkpoint: SameCheckpoint,
) -> bool
where
    SameRuntime: Fn(&'a Runtime, &'a Runtime) -> bool,
    SameCheckpoint: Fn(&'a Checkpoint, &'a Checkpoint) -> bool,
{
    captured.id == current.id
        && captured.owner == current.owner
        && captured.revision == current.revision
        && captured.status as u8 == current.status as u8
        && lease_unchanged(captured.lease, current.lease)
        && same_record(captured.runtime, current.runtime, same_runtime)
        && same_record(
            captured.background_checkpoint,
            current.background_checkpoint,
            same_checkpoint,
        )
        && captured.checkpoint_high_water == current.checkpoint_high_water
}
