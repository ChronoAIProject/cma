use super::{Member, Membership, OwnershipError};
use crate::{AgentId, SandboxId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPlacementTarget {
    pub agent_id: AgentId,
    pub sandbox_id: SandboxId,
}

/// Resolve placement from the persisted parent and one membership sample.
pub trait ParentPlacement: Send + Sync {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError>;
}

#[derive(Debug)]
pub struct WorkScope<'a> {
    pub member_instance_id: &'a str,
    pub protocol: u32,
    pub buckets: &'a [u16],
    pub placement_revision: u64,
}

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
    pub fn accepts_cursor<Key>(&self, cursor: &ScopedCursor<Key>) -> bool {
        cursor.placement_revision == self.placement_revision
    }

    pub fn accepts<Id>(&self, candidate: &ScopedCandidate<Id>) -> bool {
        candidate.placement_revision == self.placement_revision
            && candidate.shard_id == crate::sandbox_shard_id(candidate.sandbox_id.as_str())
            && self.buckets.binary_search(&candidate.shard_id).is_ok()
    }
}
