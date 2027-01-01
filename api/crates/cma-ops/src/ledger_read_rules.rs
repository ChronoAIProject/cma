#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("ledger_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerLookup<'a> {
    Id { collection: &'a str, id: &'a str },
    Workspace { sandbox: &'a str, name: &'a str },
    Worktree { workspace: &'a str, name: &'a str },
    Agents { worktree: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerField<'a> {
    pub key: &'static str,
    pub value: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerQuery<'a> {
    pub collection: &'a str,
    pub id: LedgerField<'a>,
    pub name: Option<LedgerField<'a>>,
    pub index_suffix: Option<&'static str>,
    pub sort_key: &'static str,
    pub ascending: i32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerReadPlan<'a> {
    pub current: LedgerQuery<'a>,
    pub legacy: Option<LedgerQuery<'a>>,
}

/// A named dependency is observed through both physical layouts, current first.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures ledger_lookup_rule(lookup, plan)))]
pub fn ledger_lookup(lookup: LedgerLookup<'_>) -> LedgerReadPlan<'_> {
    let (collection, key, value, name, current_suffix, legacy_key) = match lookup {
        LedgerLookup::Id { collection, id } => (collection, "_id", id, None, None, None),
        LedgerLookup::Workspace { sandbox, name } => (
            "workspaces",
            "sandbox_id",
            sandbox,
            Some(name),
            Some("_id"),
            Some("record.sandbox_id"),
        ),
        LedgerLookup::Worktree { workspace, name } => (
            "worktrees",
            "workspace_id",
            workspace,
            Some(name),
            None,
            Some("record.workspace_id"),
        ),
        LedgerLookup::Agents { worktree } => (
            "agents",
            "worktree_id",
            worktree,
            None,
            Some("_id"),
            Some("record.worktree_id"),
        ),
    };
    let current_name = match name {
        Some(value) => Some(LedgerField { key: "name", value }),
        None => None,
    };
    let current = LedgerQuery {
        collection,
        id: LedgerField { key, value },
        name: current_name,
        index_suffix: current_suffix,
        sort_key: "_id",
        ascending: 1,
    };
    let legacy = match legacy_key {
        Some(key) => {
            let legacy_name = match name {
                Some(value) => Some(LedgerField {
                    key: "record.name",
                    value,
                }),
                None => None,
            };
            Some(LedgerQuery {
                collection,
                id: LedgerField { key, value },
                name: legacy_name,
                index_suffix: Some("_id"),
                sort_key: "_id",
                ascending: 1,
            })
        }
        None => None,
    };
    LedgerReadPlan { current, legacy }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerCursorPlan {
    pub limit: i64,
    pub max_seconds: u64,
}

/// Ask for one more row than the remaining budget so excess evidence refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures ledger_cursor_rule(read, capacity, plan)))]
pub fn ledger_cursor(read: usize, capacity: u32) -> Option<LedgerCursorPlan> {
    if read > capacity as usize {
        return None;
    }
    Some(LedgerCursorPlan {
        limit: capacity as i64 - read as i64 + 1,
        max_seconds: 2,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures ledger_dependency_rule(read, capacity, next)))]
pub fn ledger_next_dependency(read: usize, capacity: u32) -> Option<usize> {
    if read >= capacity as usize {
        None
    } else {
        Some(read + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerByteCharge {
    Overflow,
    OverLimit(usize),
    Charged(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(charge => ensures ledger_byte_charge_rule(previous, size, limit, charge)))]
pub fn ledger_charge_bytes(previous: usize, size: usize, limit: usize) -> LedgerByteCharge {
    let Some(total) = previous.checked_add(size) else {
        return LedgerByteCharge::Overflow;
    };
    if total > limit {
        LedgerByteCharge::OverLimit(total)
    } else {
        LedgerByteCharge::Charged(total)
    }
}

/// A missing first row or an observation of a conflicting row refuses selection.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures ledger_selection_rule(first, conflict, row)))]
pub fn ledger_select_row<Row>(first: Option<Row>, conflict: Option<Row>) -> Option<Row> {
    if conflict.is_none() {
        first
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(inputs => ensures ledger_digest_start_rule(fingerprint, inputs)))]
pub fn ledger_digest_start(fingerprint: &[u8]) -> [&[u8]; 2] {
    [
        b"chrono.runtime.ledger.collection.authority.v1\0",
        fingerprint,
    ]
}

/// Each observation hashes the context and BSON document with their own lengths.
#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures ledger_digest_frame_rule(context, bson, frame)))]
pub fn ledger_digest_frame<'a>(context: &'a [u8], bson: &'a [u8]) -> [(u64, &'a [u8]); 2] {
    [(context.len() as u64, context), (bson.len() as u64, bson)]
}

/// Rule — Return the original observation digest, dependency count and source byte count in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_read_result_rule(digest, rows, bytes, result)))]
pub fn ledger_read_result<T>(digest: T, rows: usize, bytes: usize) -> (T, u64, u64) {
    (digest, rows as u64, bytes as u64)
}
