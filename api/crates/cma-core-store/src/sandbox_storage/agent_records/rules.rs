//! When a stored Agent row agrees with the Agent it holds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The text columns of an Agent row, beside the Agent they are copied from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentTexts<T> {
    pub id: T,
    pub owner: T,
    pub sandbox: T,
    pub workspace: T,
    pub worktree: T,
    pub creation_key: T,
    pub creation_fingerprint: T,
    pub updated_at: T,
    pub work_ready_at: T,
}

/// Rule — All nine text columns are present and equal to the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures agent_texts_rule(stored, value, matches)))]
pub fn agent_texts_match(stored: AgentTexts<Option<&str>>, value: AgentTexts<&str>) -> bool {
    matches!(stored.id, Some(id) if id == value.id)
        && matches!(stored.owner, Some(owner) if owner == value.owner)
        && matches!(stored.sandbox, Some(sandbox) if sandbox == value.sandbox)
        && matches!(stored.workspace, Some(workspace) if workspace == value.workspace)
        && matches!(stored.worktree, Some(worktree) if worktree == value.worktree)
        && matches!(stored.creation_key, Some(key) if key == value.creation_key)
        && matches!(stored.creation_fingerprint, Some(print) if print == value.creation_fingerprint)
        && matches!(stored.updated_at, Some(updated) if updated == value.updated_at)
        && matches!(stored.work_ready_at, Some(ready) if ready == value.work_ready_at)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentNumbers<T> {
    pub next_fence: T,
    pub revision: T,
    pub last_seq: T,
}

/// Rule — The next work fence, the revision and the log sequence are present and equal to the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures agent_numbers_rule(stored, value, matches)))]
pub fn agent_numbers_match(stored: AgentNumbers<Option<i64>>, value: AgentNumbers<i64>) -> bool {
    stored.next_fence == Some(value.next_fence)
        && stored.revision == Some(value.revision)
        && stored.last_seq == Some(value.last_seq)
}

/// One stored lease column. A missing column is not the same as a stored null.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LeaseColumn<'a> {
    Missing,
    Null,
    Text(&'a str),
    Signed(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredLease<'a> {
    pub holder: LeaseColumn<'a>,
    pub fence: LeaseColumn<'a>,
    pub expires_at: LeaseColumn<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HeldLease<'a> {
    pub holder: &'a str,
    pub fence: i64,
    pub expires_at: &'a str,
}

/// Rule — A held lease equals its three columns. Without a lease all three columns are a stored null.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures agent_lease_rule(stored, held, matches)))]
pub fn agent_lease_matches(stored: StoredLease<'_>, held: Option<HeldLease<'_>>) -> bool {
    match held {
        Some(held) => {
            matches!(stored.holder, LeaseColumn::Text(holder) if holder == held.holder)
                && matches!(stored.fence, LeaseColumn::Signed(fence) if fence == held.fence)
                && matches!(stored.expires_at, LeaseColumn::Text(at) if at == held.expires_at)
        }
        None => {
            matches!(stored.holder, LeaseColumn::Null)
                && matches!(stored.fence, LeaseColumn::Null)
                && matches!(stored.expires_at, LeaseColumn::Null)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredShard {
    Missing,
    Narrow(i32),
    Wide(i64),
    Other,
}

/// Rule — A stored shard equals the bucket of the Sandbox in either integer width. An older row without a shard stays readable.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_shard_rule(stored, bucket, matches)))]
pub fn stored_shard_matches(stored: StoredShard, bucket: u16) -> bool {
    match stored {
        StoredShard::Missing => true,
        StoredShard::Narrow(shard) => shard == bucket as i32,
        StoredShard::Wide(shard) => shard == bucket as i64,
        StoredShard::Other => false,
    }
}

/// Rule — The status and the work hint are present and equal. The runtime generation may be missing, but never different.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures agent_state_rule(status_equal, pending, stored_pending, generation_equal, matches)))]
pub fn agent_state_matches(
    status_equal: bool,
    pending: bool,
    stored_pending: Option<bool>,
    generation_equal: Option<bool>,
) -> bool {
    status_equal && stored_pending == Some(pending) && !matches!(generation_equal, Some(false))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnPolicyRefusal {
    Invalid,
    OtherIncarnation,
}

/// Rule — A turn timeout is read only when it is valid, and then only for the Agent incarnation it was made for.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires valid ==> same_incarnation.requires(()),
    ensures turn_policy_rule(valid, same_incarnation, result)
))]
pub fn turn_policy<F: FnOnce() -> bool>(
    valid: bool,
    same_incarnation: F,
) -> Result<(), TurnPolicyRefusal> {
    if !valid {
        Err(TurnPolicyRefusal::Invalid)
    } else if same_incarnation() {
        Ok(())
    } else {
        Err(TurnPolicyRefusal::OtherIncarnation)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateRefusal {
    Conflict,
    Sequence,
}

/// Rule — A new Agent has revision one, no Skill material and an empty log. The log is judged last.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_create_rule(revision, has_skills, last_seq, result)))]
pub fn agent_create(
    revision: u64,
    has_skills: bool,
    last_seq: u64,
) -> Result<(), AgentCreateRefusal> {
    if revision != 1 || has_skills {
        Err(AgentCreateRefusal::Conflict)
    } else if last_seq != 0 {
        Err(AgentCreateRefusal::Sequence)
    } else {
        Ok(())
    }
}
