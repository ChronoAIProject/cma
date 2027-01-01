//! Compare an Agent write with the exact revision held in the lifecycle transaction.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_write_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleWriteRefusal {
    Missing,
    Conflict,
}

/// Rule — A present Agent authorizes only the exact successor of the expected nonmaximal revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_agent_revision_rule(stored, expected, proposed, result)))]
pub fn lifecycle_agent_revision(
    stored: Option<u64>,
    expected: u64,
    proposed: u64,
) -> Result<(), LifecycleWriteRefusal> {
    let current = stored.ok_or(LifecycleWriteRefusal::Missing)?;
    let next = expected
        .checked_add(1)
        .ok_or(LifecycleWriteRefusal::Conflict)?;
    if current != expected || proposed != next {
        return Err(LifecycleWriteRefusal::Conflict);
    }
    Ok(())
}
