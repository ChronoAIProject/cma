//! Decisions for admitting and recovering Agent slots.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_slot_rules_spec.rs");

use crate::filesystem_rules::{path_components_equal, PathPart};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeldSlot<'a> {
    pub id: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_slot_rule(slots@, request, excluding, result)))]
pub fn holds_agent_slot(slots: &[HeldSlot<'_>], request: &str, excluding: Option<&str>) -> bool {
    if same_slot(excluding, request) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slots.len(), !same_slot_spec(excluding, request),
            forall |i: int| 0 <= i < index ==> (#[trigger] slots@[i]).id@ != request@,
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        if slots[index].id == request {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_slot_rule(excluding, id, result)))]
pub fn same_slot(excluding: Option<&str>, id: &str) -> bool {
    matches!(excluding, Some(excluded) if excluded == id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_worktree_rule(slots@, request, excluding, result)))]
pub fn holds_agent_worktree(
    slots: &[HeldSlot<'_>],
    request: &str,
    excluding: Option<&str>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slots.len(),
            forall |i: int| 0 <= i < index ==> !(#[trigger] worktree_held(&slots@[i], request, excluding)),
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        if !same_slot(excluding, slots[index].id) && slots[index].worktree == request {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(worktree_held(&slots@[index as int], request, excluding));
                assert(exists |i: int| 0 <= i < slots.len() && #[trigger] worktree_held(&slots@[i], request, excluding));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dormant_count_rule(slots@, excluding, result)))]
pub fn dormant_count(slots: &[HeldSlot<'_>], excluding: Option<&str>) -> usize {
    let mut index = 0;
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant count <= index <= slots.len(), count as nat == occupied_prefix(slots@, excluding, index as nat),
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        if !same_slot(excluding, slots[index].id) {
            count += 1;
        }
        index += 1;
    }
    count
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures occupancy_rule(live, dormant, limit, result)))]
pub fn fits_agent_capacity(live: usize, dormant: usize, limit: usize) -> bool {
    live < limit && dormant < limit - live
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SlotRefusal {
    AlreadyOpen,
    CapacityReached,
    WorktreeOwned,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_admission_rule(live@, dormant@, slot, worktree, excluding, limit, result)))]
pub fn slot_admission(
    live: &[HeldSlot<'_>],
    dormant: &[HeldSlot<'_>],
    slot: &str,
    worktree: &str,
    excluding: Option<&str>,
    limit: usize,
) -> Option<SlotRefusal> {
    let dormant_conflict = holds_agent_slot(dormant, slot, excluding);
    if holds_agent_slot(live, slot, None) || dormant_conflict {
        return Some(SlotRefusal::AlreadyOpen);
    }
    if !fits_agent_capacity(live.len(), dormant_count(dormant, excluding), limit) {
        return Some(SlotRefusal::CapacityReached);
    }
    if holds_agent_worktree(live, worktree, None)
        || holds_agent_worktree(dormant, worktree, excluding)
    {
        return Some(SlotRefusal::WorktreeOwned);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_nul_rule(bytes@, result)))]
pub fn agent_contains_nul(bytes: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == 0 {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_command_rule(program@, args@, result)))]
pub fn valid_agent_command(program: &[u8], args: &[&[u8]]) -> bool {
    if program.is_empty() || agent_contains_nul(program) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= args.len(), program.len() > 0, !agent_nul_rule(program@, true),
            forall |i: int| 0 <= i < index ==> !(#[trigger] agent_nul_rule((args@[i])@, true)),
        decreases args.len() - index,
    ))]
    while index < args.len() {
        if agent_contains_nul(args[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublishedPath {
    Refuse,
    CheckDirectory,
    Proceed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_home_rule(requested@, expected@, published, result)))]
pub fn slot_home(
    requested: &[PathPart<'_>],
    expected: &[PathPart<'_>],
    published: bool,
) -> PublishedPath {
    if requested.len() != expected.len()
        || !path_components_equal(requested, 0, expected, 0, requested.len())
    {
        PublishedPath::Refuse
    } else if published {
        PublishedPath::CheckDirectory
    } else {
        PublishedPath::Proceed
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_path_rule(&parsed, published, result)))]
pub fn slot_worktree<T>(parsed: Option<T>, published: bool) -> PublishedPath {
    if parsed.is_none() {
        PublishedPath::Refuse
    } else if published {
        PublishedPath::CheckDirectory
    } else {
        PublishedPath::Proceed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DurableIdentity {
    Slot,
    Worktree,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durable_open_rule(identity, active, result)))]
pub fn admit_durable_open(
    identity: DurableIdentity,
    active: bool,
) -> Result<(), (&'static str, &'static str)> {
    if !active {
        return Ok(());
    }
    match identity {
        DurableIdentity::Slot => Err((
            "agent_already_open",
            "agent slot has a durable open without a completed close",
        )),
        DurableIdentity::Worktree => Err((
            "worktree_agent_exists",
            "worktree already has a durable agent open",
        )),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prior_writer_rule(writer, current, result)))]
pub fn requires_prior_writer_clear(writer: Option<&str>, current: &str) -> bool {
    matches!(writer, Some(boot) if boot != current)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WriterPreflight {
    ReturnFaults,
    RequireBoundary,
    Publish,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_preflight_rule(count, fresh_namespace, result)))]
pub fn prior_writer_preflight(count: usize, fresh_namespace: bool) -> WriterPreflight {
    if count == 0 {
        WriterPreflight::ReturnFaults
    } else if fresh_namespace {
        WriterPreflight::Publish
    } else {
        WriterPreflight::RequireBoundary
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SlotResourceIdentity<'a> {
    pub id: &'a str,
    pub home: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_launch_rule(&record, &request, result)))]
pub fn retained_launch_matches(
    record: SlotResourceIdentity<'_>,
    request: SlotResourceIdentity<'_>,
) -> bool {
    record.id == request.id && record.home == request.home && record.worktree == request.worktree
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_conversation_rule(&adoption, conversation, requested, result)))]
pub fn retained_conversation_matches<T>(
    adoption: Option<T>,
    conversation: Option<&str>,
    requested: &str,
) -> bool {
    adoption.is_none() && same_slot(conversation, requested)
}
