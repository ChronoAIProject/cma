//! Whether a stored Sandbox is still the one that an effect was authorized for.

use cma_types::{SandboxId, SubjectId};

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

/// Exact persisted authority a lifecycle side effect was observed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxMutationGuard<Runtime, Checkpoint> {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub expected_revision: u64,
    pub status: SandboxStatus,
    pub op_lease: Option<ActiveOpLease>,
    pub runtime: Option<Runtime>,
    pub background_checkpoint: Option<Box<Checkpoint>>,
    pub checkpoint_epoch_high_water: u64,
}

impl<Runtime, Checkpoint> SandboxMutationGuard<Runtime, Checkpoint> {
    // formal: no decision — Retain each observed field and the original option.
    pub fn capture<'a, Source: ?Sized>(sandbox: &'a Source) -> Self
    where
        &'a Source: Into<SandboxCustody<'a, Runtime, Checkpoint>>,
        Runtime: Clone + 'a,
        Checkpoint: Clone + 'a,
    {
        let sandbox = sandbox.into();
        Self {
            sandbox_id: SandboxId(sandbox.id.to_owned()),
            owner: SubjectId(sandbox.owner.to_owned()),
            expected_revision: sandbox.revision,
            status: sandbox.status,
            op_lease: sandbox.lease.cloned(),
            runtime: sandbox.runtime.cloned(),
            background_checkpoint: sandbox.background_checkpoint.cloned().map(Box::new),
            checkpoint_epoch_high_water: sandbox.checkpoint_high_water,
        }
    }

    /// Compare the captured content. Durable writers also fence live authority at the write.
    // formal: core — Project both stored observations and compare the exact retained custody. | mutation_guard::custody_unchanged
    pub fn matches<'a, Source: ?Sized>(&self, sandbox: &'a Source) -> bool
    where
        &'a Source: Into<SandboxCustody<'a, Runtime, Checkpoint>>,
        Runtime: PartialEq + 'a,
        Checkpoint: PartialEq + 'a,
    {
        let captured = SandboxCustody {
            id: self.sandbox_id.as_str(),
            owner: self.owner.as_str(),
            revision: self.expected_revision,
            status: self.status,
            lease: self.op_lease.as_ref(),
            runtime: self.runtime.as_ref(),
            background_checkpoint: self.background_checkpoint.as_deref(),
            checkpoint_high_water: self.checkpoint_epoch_high_water,
        };
        custody_unchanged(&captured, &sandbox.into(), Runtime::eq, Checkpoint::eq)
    }
}

// Rule — Two optional records are the same when both are absent, or when both are present and the given comparison of these two records says so.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires same_record_has_one_answer(left, right, equal),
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
    requires custody_has_one_answer(captured, current, same_runtime, same_checkpoint),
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
