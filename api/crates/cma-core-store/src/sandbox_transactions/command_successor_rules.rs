//! Decide who may continue a lost Revive and how a Pause or Revive is named.

use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("command_successor_rules_spec.rs");

/// Rule — A member continues a lost Revive only at the current placement revision, as the owner of the Sandbox, and while the shard is in its own work.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures lost_revive_placement_rule(current_revision, owner, scope_revision, member, shards@, shard, accepted)))]
pub fn lost_revive_placement(
    current_revision: u64,
    owner: &str,
    scope_revision: u64,
    member: &str,
    shards: &[u16],
    shard: u16,
) -> bool {
    if current_revision != scope_revision {
        return false;
    }
    let owned = member == owner;
    if !owned {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            current_revision == scope_revision,
            member@ == owner@,
            index <= shards.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] shards@[i] != shard,
        decreases shards.len() - index,
    ))]
    while index < shards.len() {
        if shards[index] == shard {
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — A Pause command names the Pause admission. Every other lifecycle command names the Revive admission.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures lifecycle_admission_action_rule(kind, action)))]
pub fn lifecycle_admission_action(kind: MajorOpKind) -> &'static str {
    match kind {
        MajorOpKind::PauseSandbox => "pause.admit",
        _ => "revive.admit",
    }
}
