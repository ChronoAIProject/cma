use sha2::{Digest, Sha256};

use super::{Member, Membership, OwnershipError, PROTOCOL_VERSION};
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

/// Transitional Agent placement for callers migrating to parent placement in Wave 2.
/// An existing owner remains eligible at its limit: it already occupies a slot.
/// Only the current owner may release for rebalance; this function grants no lease.
pub fn candidates<'a>(
    agent: &AgentId,
    membership: &'a Membership,
    current_owner: Option<&str>,
) -> Result<Vec<&'a Member>, OwnershipError> {
    membership.require_compatible()?;
    let mut ranked: Vec<_> = membership
        .members
        .iter()
        .filter(|member| {
            member.is_live(membership.now_ms)
                && !member.draining
                && member.protocol == PROTOCOL_VERSION
                && (member.owned_agents < member.max_owned_agents
                    || current_owner == Some(member.instance_id.as_str()))
        })
        .map(|member| (score(agent, &member.instance_id), member))
        .collect();
    ranked.sort_unstable_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| left.instance_id.cmp(&right.instance_id))
    });
    Ok(ranked.into_iter().map(|(_, member)| member).collect())
}

fn score(agent: &AgentId, instance_id: &str) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cma-agent-manager-placement-v1\0");
    digest.update((agent.as_str().len() as u64).to_be_bytes());
    digest.update(agent.as_str().as_bytes());
    digest.update(instance_id.as_bytes());
    digest.finalize().into()
}
