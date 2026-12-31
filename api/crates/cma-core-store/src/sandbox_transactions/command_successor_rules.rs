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

/// Who asks for the next operation, with the values that name it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum SuccessorAuthority<'a, C> {
    Command,
    Control(C),
    LostRevive {
        revision: u64,
        member: &'a str,
        shards: &'a [u16],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationName<C> {
    /// The identifier of the stored command.
    Control(C),
    /// The loss of the runtime at this revision.
    Loss(u64),
    /// The key of this admission.
    Admission(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuccessorRefusal {
    Unplaced,
    Conflict,
}

/// Rule — The current owner numbers the operation. Without a placement nothing else is judged. A lost Revive outside its placement conflicts before its revision is advanced. Each authority has its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures successor_name_rule(owner, authority, shard, kind, revision, named)))]
pub fn successor_name<'a, C>(
    owner: Option<(u64, &'a str)>,
    authority: SuccessorAuthority<'_, C>,
    shard: u16,
    kind: MajorOpKind,
    revision: u64,
) -> Result<(&'a str, OperationName<C>), SuccessorRefusal> {
    let Some((current_revision, owner)) = owner else {
        return Err(SuccessorRefusal::Unplaced);
    };
    let name = match authority {
        SuccessorAuthority::Control(command) => OperationName::Control(command),
        SuccessorAuthority::Command => OperationName::Admission(lifecycle_admission_action(kind)),
        SuccessorAuthority::LostRevive {
            revision: scope_revision,
            member,
            shards,
        } => {
            if !lost_revive_placement(
                current_revision,
                owner,
                scope_revision,
                member,
                shards,
                shard,
            ) {
                return Err(SuccessorRefusal::Conflict);
            }
            match revision.checked_add(1) {
                Some(next) => OperationName::Loss(next),
                None => return Err(SuccessorRefusal::Conflict),
            }
        }
    };
    Ok((owner, name))
}
