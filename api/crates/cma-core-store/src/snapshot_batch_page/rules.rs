//! Plan bounded reads and classify the existing page envelopes.

use crate::{
    snapshot_agent_projection::rules::projection_revision_matches,
    snapshot_batched_children::rules::{child_envelope, ChildEnvelope},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageEnvelope {
    Sandbox,
    Child(ChildEnvelope),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_envelope_rule(tag, result)))]
pub fn page_envelope(tag: &str) -> PageEnvelope {
    if tag == "sandbox" {
        PageEnvelope::Sandbox
    } else {
        PageEnvelope::Child(child_envelope(tag))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures union_batch_size_rule(count, result)))]
pub fn union_batch_size(count: usize) -> Option<u32> {
    if count > ((u32::MAX - 64) / 16) as usize {
        None
    } else {
        Some(count as u32 * 16 + 64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InventoryPageWindow {
    pub query_limit: i64,
    pub cursor_batch: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_window_rule(limit, maximum, result)))]
pub fn inventory_window(limit: u16, maximum: u16) -> Option<InventoryPageWindow> {
    if limit == 0 || limit > maximum {
        None
    } else {
        Some(InventoryPageWindow {
            query_limit: i64::from(limit) + 1,
            cursor_batch: u32::from(limit) + 2,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_continuation_rule(rows, limit, result)))]
pub fn inventory_has_next(rows: usize, limit: u16) -> bool {
    rows > usize::from(limit)
}

// MongoDB 8.0 document_source_lookup.cpp:608 bounds the intermediate $lookup document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const LOOKUP_INTERMEDIATE_SIZE_LIMIT: i32 = 4568;

// MongoDB 8.0 error_codes.yml:563 defines BSONObjectTooLarge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const BSON_OBJECT_TOO_LARGE: i32 = 10334;

// MongoDB 8.0 update_stage.cpp:335 rejects an update past the BSON user document limit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const UPDATE_BSON_SIZE_LIMIT: i32 = 17419;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bson_size_fallback_rule(command_code, result)))]
pub fn uses_bson_size_fallback(command_code: Option<i32>) -> bool {
    matches!(
        command_code,
        Some(LOOKUP_INTERMEDIATE_SIZE_LIMIT | BSON_OBJECT_TOO_LARGE | UPDATE_BSON_SIZE_LIMIT)
    )
}

/// Without a stored parent no child query is sent.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures children_read_rule(parents, read)))]
pub fn children_are_read(parents: usize) -> bool {
    parents > 0
}

/// A field of a joined row, or one entry of its list.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JoinedField<T> {
    Missing,
    OtherType,
    Found(T),
}

/// A missing or wrongly typed field is refused. It never counts as an empty list.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures joined_value_rule(field, value)))]
pub fn joined_value<T>(field: JoinedField<T>) -> Option<T> {
    match field {
        JoinedField::Found(value) => Some(value),
        JoinedField::Missing | JoinedField::OtherType => None,
    }
}

/// One stored Sandbox with the children that were read for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PageSlot<'a, S, W, T, A> {
    pub sandbox: &'a S,
    pub workspaces: &'a [W],
    pub worktrees: &'a [T],
    pub agents: &'a [A],
}

/// Without its Sandbox a requested ID has no result, whatever children were found. A Sandbox without children has empty lists.
#[cfg_attr(verus_keep_ghost, verus_spec(slot => ensures page_slot_rule(sandbox, workspaces, worktrees, agents, slot)))]
pub fn page_slot<'a, S, W, T, A>(
    sandbox: Option<&'a S>,
    workspaces: Option<&'a [W]>,
    worktrees: Option<&'a [T]>,
    agents: Option<&'a [A]>,
) -> Option<PageSlot<'a, S, W, T, A>> {
    match sandbox {
        None => None,
        Some(sandbox) => Some(PageSlot {
            sandbox,
            workspaces: match workspaces {
                Some(rows) => rows,
                None => &[],
            },
            worktrees: match worktrees {
                Some(rows) => rows,
                None => &[],
            },
            agents: match agents {
                Some(rows) => rows,
                None => &[],
            },
        }),
    }
}

/// Every indexed identity column of a child row and its revision agree with the decoded record.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures lineage_row_rule(expected@, stored@, revision, stored_revision, matches)))]
pub fn lineage_matches<const N: usize>(
    expected: [&str; N],
    stored: [Option<&str>; N],
    revision: u64,
    stored_revision: Option<i64>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= N,
        lineage_prefix(expected@, stored@, index as int),
        decreases N - index
    ))]
    while index < N {
        let Some(value) = stored[index] else {
            return false;
        };
        if value != expected[index] {
            return false;
        }
        index += 1;
    }
    projection_revision_matches(revision, stored_revision)
}
