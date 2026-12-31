//! Decisions for a held retirement transaction and a replay of its lost reply.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_guard_spec.rs");

use crate::indexed_deactivation_rules::{
    immutable_inventory_context_matches, inventory_context_matches, same_counters, InventoryContext,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePhase {
    Original,
    Retry,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupAction {
    Delete,
    VerifyOnly,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Operation(i64),
    Authority,
    Cleanup(bool),
    Scope,
    Process,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowPlan {
    Compare,
    Keep,
    DeleteOperation,
    DeleteAuthority,
    DeleteCleanup,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadLimit {
    Selection,
    Scan,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupRelation {
    Shared,
    Selected,
    Unrelated,
}

/// Advance the revision once and retire only the operations, authority and corresponding terminal rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debit_counters_rule(before, operations, authority, result)))]
pub fn debit_counters(before: &[i64; 5], operations: i64, authority: i64) -> Option<[i64; 5]> {
    let revision = before[0].checked_add(1)?;
    let active = before[2].checked_sub(operations)?;
    let held = before[3].checked_sub(authority)?;
    let terminal = before[4].checked_sub(operations)?;
    if active < 0 || held < 0 || terminal < 0 {
        return None;
    }
    Some([revision, before[1], active, held, terminal])
}

/// Only SQLite free pages may grow. All other geometry and immutable coordinates are fixed, and every counter must equal its planned value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures post_image_rule(before, after, accounting, result)))]
pub fn post_image(before: InventoryContext<'_>, after: InventoryContext<'_>, accounting: &[i64; 5]) -> bool {
    immutable_inventory_context_matches(before, after)
        && same_counters(accounting, after.accounting)
        && before.geometry[0] == after.geometry[0]
        && before.geometry[1] == after.geometry[1]
        && before.geometry[3] == after.geometry[3]
        && after.geometry[2] >= before.geometry[2]
}

/// An identical snapshot takes precedence. Recover only the exact expected post-image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_phase_rule(before, current, accounting, result)))]
pub fn source_phase(before: InventoryContext<'_>, current: InventoryContext<'_>, accounting: &[i64; 5]) -> SourcePhase {
    if inventory_context_matches(before, current) {
        SourcePhase::Original
    } else if post_image(before, current, accounting) {
        SourcePhase::Retry
    } else {
        SourcePhase::Reject
    }
}

/// Only the exact original count and digest permit deletion. An empty retry can only recheck shared rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures group_action_rule(phase, seen, actual, proof, counts, result)))]
pub fn group_action(phase: SourcePhase, seen: u64, actual: &str, proof: &str, counts: (i64, i64, i64)) -> GroupAction {
    match phase {
        SourcePhase::Original => {
            let size = counts.0 as i128 + counts.1 as i128 + counts.2 as i128;
            if size == seen as i128 && actual == proof {
                return GroupAction::Delete;
            }
        }
        SourcePhase::Retry if seen == 0 => return GroupAction::VerifyOnly,
        _ => {}
    }
    GroupAction::Reject
}

/// Compare all initial source rows before the first delete. Always recheck shared counters, never delete them or a process.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_row_plan_rule(action, row, applying, result)))]
pub fn source_row_plan(action: GroupAction, row: SourceKind, applying: bool) -> RowPlan {
    match action {
        GroupAction::Reject => RowPlan::Refuse,
        GroupAction::VerifyOnly => match row {
            SourceKind::Scope if !applying => RowPlan::Compare,
            _ => RowPlan::Keep,
        },
        GroupAction::Delete if !applying => RowPlan::Compare,
        GroupAction::Delete => match row {
            SourceKind::Operation(_) => RowPlan::DeleteOperation,
            SourceKind::Authority => RowPlan::DeleteAuthority,
            SourceKind::Cleanup(_) => RowPlan::DeleteCleanup,
            SourceKind::Scope => RowPlan::Keep,
            SourceKind::Process => RowPlan::Refuse,
        },
    }
}

/// Every delete and the final revision comparison must affect one row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures single_source_write_rule(changed, result)))]
pub fn single_source_write(changed: usize) -> bool {
    changed == 1
}

/// Issue durable evidence only after an empty source rescan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures empty_rescan_rule(remaining, result)))]
pub fn empty_rescan(remaining: u64) -> bool {
    remaining == 0
}

/// Require exactly the retained, nonempty group and at most 16,384 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selection_size_rule(rows, records, result)))]
pub fn selection_size(rows: usize, records: u32) -> bool {
    rows > 0 && rows <= 16_384 && rows == records as usize
}

/// Scan at most 262,144 rows or 256 MiB; charge the retained selection, including its context, against 32 MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_source_rule(limit, rows, previous, row, result)))]
pub fn charge_source(limit: ReadLimit, rows: u64, previous: usize, row: usize) -> Option<usize> {
    let bytes = previous.checked_add(row)?;
    match limit {
        ReadLimit::Selection if bytes > 32 * 1024 * 1024 => None,
        ReadLimit::Scan if rows > 262_144 || bytes > 256 * 1024 * 1024 => None,
        _ => Some(bytes),
    }
}

/// Retire completed operations and spent cleanup reservations. Keep live process evidence out of every selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selectable_row_rule(row, result)))]
pub fn selectable_row(row: SourceKind) -> bool {
    match row {
        SourceKind::Operation(status) => status == 2,
        SourceKind::Process => false,
        SourceKind::Cleanup(available) => !available,
        _ => true,
    }
}

/// Bind both required source tables to the complete inventory digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selection_sealed_rule(operations, authority, computed, recorded, result)))]
pub fn selection_sealed(operations: i64, authority: i64, computed: &str, recorded: &str) -> bool {
    operations != 0 && authority != 0 && computed == recorded
}

/// A shared scope has no group key and never contributes to the selected digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures classify_group_rule(resource, requested, result)))]
pub fn classify_group(resource: Option<&str>, requested: &str) -> GroupRelation {
    match resource {
        None => GroupRelation::Shared,
        Some(value) if value == requested => GroupRelation::Selected,
        Some(_) => GroupRelation::Unrelated,
    }
}

/// Require a literal resource key in the retained list, including the final element.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_key_rule(entries, key, result)))]
pub fn retired_key(entries: &[String], key: &str) -> Option<usize> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= entries@.len(),
            forall|j: int| 0 <= j < i ==> (#[trigger] entries@[j])@ != key@,
        decreases entries@.len() - i,
    ))]
    while i < entries.len() {
        if entries[i].as_str() == key {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The observation must name this Sandbox, bound Home and generation, with deletion evidence for this exact group.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_subject_rule(sandbox, expected, home, bound, generation, current, removed, deleted, key, result)))]
pub fn snapshot_subject(sandbox: &str, expected: &str, home: &str, bound: Option<&str>, generation: u64, current: u64, removed: &[String], deleted: &[String], key: &str) -> bool {
    sandbox == expected && bound == Some(home) && current == generation
        && (retired_key(deleted, key).is_some() || retired_key(removed, key).is_some())
}
