//! Scoped work and cursors from a single Sandbox placement snapshot.

use cma_types::{sandbox_shard_id, AgentId, SandboxId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("placement_spec.rs");

mod checks;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPlacementTarget {
    pub agent_id: AgentId,
    pub sandbox_id: SandboxId,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct WorkScope<'a> {
    pub member_instance_id: &'a str,
    pub protocol: u32,
    pub buckets: &'a [u16],
    pub placement_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub struct ScopedCursor<Key> {
    pub placement_revision: u64,
    pub after: Key,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScopedCandidate<Id> {
    pub id: Id,
    pub sandbox_id: SandboxId,
    pub shard_id: u16,
    pub placement_revision: u64,
}

pub struct DuePage<Id, Key> {
    pub candidates: Vec<ScopedCandidate<Id>>,
    pub next: Option<ScopedCursor<Key>>,
}

impl WorkScope<'_> {
    // Rule — Accept a cursor exactly when its placement revision is current.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_placement_result(self.placement_revision, cursor.placement_revision, result)))]
    pub fn accepts_cursor<Key>(&self, cursor: &ScopedCursor<Key>) -> bool {
        cursor.placement_revision == self.placement_revision
    }

    // formal: core — Check revision, canonical parent shard, then bucket membership. | placement::checks::accepts_candidate
    pub fn accepts<Id>(&self, candidate: &ScopedCandidate<Id>) -> bool {
        checks::accepts_candidate(
            self.placement_revision,
            candidate.placement_revision,
            candidate.shard_id,
            || sandbox_shard_id(candidate.sandbox_id.as_str()),
            |shard| self.buckets.binary_search(&shard).is_ok(),
        )
    }
}

#[cfg(test)]
mod tests;
