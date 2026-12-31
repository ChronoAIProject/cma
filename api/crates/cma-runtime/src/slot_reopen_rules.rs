//! Custody decisions for reopening an existing Agent slot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("slot_reopen_rules_spec.rs");

use crate::agent_slot_rules::{
    fits_agent_capacity, holds_agent_slot, holds_agent_worktree, retained_conversation_matches,
    HeldSlot, SlotRefusal,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenWriter<'a> {
    pub boot: &'a str,
    pub operation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PrepareWriter<'a> {
    Refuse,
    Reuse,
    Unclaimed,
    CheckPriorBoot(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublishWriter {
    Refuse,
    Reuse,
    Record,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_reopen_writer_rule(left, right, result)))]
pub fn same_reopen_writer(left: ReopenWriter<'_>, right: ReopenWriter<'_>) -> bool {
    left.boot == right.boot && left.operation == right.operation
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepare_writer_rule(observed, expected, preclaimed, result)))]
pub fn prepare_reopen_writer<'a>(
    observed: Option<ReopenWriter<'a>>,
    expected: ReopenWriter<'_>,
    preclaimed: bool,
) -> PrepareWriter<'a> {
    match observed {
        Some(writer) if same_reopen_writer(writer, expected) => PrepareWriter::Reuse,
        _ if preclaimed => PrepareWriter::Refuse,
        None => PrepareWriter::Unclaimed,
        Some(writer) => PrepareWriter::CheckPriorBoot(writer.boot),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publish_writer_rule(
    observed, expected, claimed, conversation, requested, result
)))]
pub fn publish_reopen_writer(
    observed: Option<ReopenWriter<'_>>,
    expected: ReopenWriter<'_>,
    claimed: bool,
    conversation: Option<&str>,
    requested: &str,
) -> PublishWriter {
    if !matches!(conversation, Some(id) if id == requested) {
        return PublishWriter::Refuse;
    }
    match observed {
        Some(writer) if same_reopen_writer(writer, expected) => PublishWriter::Reuse,
        None if !claimed => PublishWriter::Record,
        _ => PublishWriter::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenPaths<'a> {
    pub home: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_paths_rule(retained, requested, result)))]
pub fn reopen_paths_match(retained: ReopenPaths<'_>, requested: ReopenPaths<'_>) -> bool {
    retained.home == requested.home && retained.worktree == requested.worktree
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_reopen_rule(retained, requested, &adoption, conversation, requested_id, result)))]
pub fn retained_reopen_matches<T>(
    retained: ReopenPaths<'_>,
    requested: ReopenPaths<'_>,
    adoption: Option<T>,
    conversation: Option<&str>,
    requested_id: &str,
) -> bool {
    reopen_paths_match(retained, requested)
        && retained_conversation_matches(adoption, conversation, requested_id)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DormantClaim<'a> {
    pub slot: HeldSlot<'a>,
    pub operation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DormantUsage {
    pub slot_held: bool,
    pub worktree_held: bool,
    pub count: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_usage_rule(slots@, operation, slot, worktree, result)))]
pub fn dormant_reopen_usage(
    slots: &[DormantClaim<'_>],
    operation: &str,
    slot: &str,
    worktree: &str,
) -> DormantUsage {
    let mut index = 0;
    let mut count = 0;
    let mut slot_held = false;
    let mut worktree_held = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            count <= index <= slots.len(),
            count as nat == foreign_prefix(slots@, operation, index as nat),
            slot_held == (exists |i: int| 0 <= i < index && #[trigger] foreign_slot(&slots@[i], operation, slot)),
            worktree_held == (exists |i: int| 0 <= i < index && #[trigger] foreign_worktree(&slots@[i], operation, worktree)),
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        let claim = &slots[index];
        if claim.operation != operation {
            count += 1;
            slot_held = slot_held || claim.slot.id == slot;
            worktree_held = worktree_held || claim.slot.worktree == worktree;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(slot_held == ((exists |i: int| 0 <= i < index && #[trigger] foreign_slot(&slots@[i], operation, slot))
                || foreign_slot(&slots@[index as int], operation, slot)));
            assert(worktree_held == ((exists |i: int| 0 <= i < index && #[trigger] foreign_worktree(&slots@[i], operation, worktree))
                || foreign_worktree(&slots@[index as int], operation, worktree)));
        }
        index += 1;
    }
    DormantUsage {
        slot_held,
        worktree_held,
        count,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_admission_rule(
    live@, dormant@, operation, slot, worktree, limit, result
)))]
pub fn reopen_admission(
    live: &[HeldSlot<'_>],
    dormant: &[DormantClaim<'_>],
    operation: &str,
    slot: &str,
    worktree: &str,
    limit: usize,
) -> Option<SlotRefusal> {
    let usage = dormant_reopen_usage(dormant, operation, slot, worktree);
    if holds_agent_slot(live, slot, None) || usage.slot_held {
        return Some(SlotRefusal::AlreadyOpen);
    }
    if holds_agent_worktree(live, worktree, None) || usage.worktree_held {
        return Some(SlotRefusal::WorktreeOwned);
    }
    if !fits_agent_capacity(live.len(), usage.count, limit) {
        return Some(SlotRefusal::CapacityReached);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_write_rule(required, written, result)))]
pub fn reopen_write_confirmed(required: bool, written: bool) -> bool {
    !required || written
}
