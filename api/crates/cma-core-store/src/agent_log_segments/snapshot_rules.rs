//! Exact command and accepted evidence for a server-confirmed Agent snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("snapshot_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotFind<'a, T> {
    pub collection: &'a str,
    pub identity: (&'static str, &'a str),
    pub limit: i64,
    pub single_batch: bool,
    pub projection: Option<(&'static str, T)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_snapshot_find_rule(collection, agent_id, budget, plan)))]
pub fn snapshot_find<'a, T>(
    collection: &'a str,
    agent_id: &'a str,
    budget: Option<T>,
) -> SnapshotFind<'a, T> {
    SnapshotFind {
        collection,
        identity: ("_id", agent_id),
        limit: 1,
        single_batch: true,
        projection: match budget {
            Some(budget) => Some(("projection", budget)),
            None => None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_snapshot_cursor_rule(session, observed, cursor_id, valid)))]
pub fn snapshot_cursor(
    session: Option<(u32, u32)>,
    observed: (u32, u32),
    cursor_id: Option<i64>,
) -> bool {
    match (session, cursor_id) {
        (Some((time, increment)), Some(0)) => time == observed.0 && increment == observed.1,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures agent_snapshot_row_rule(rows, row)))]
pub fn snapshot_row<T>(rows: &[T]) -> Option<&T> {
    if rows.len() != 1 {
        return None;
    }
    Some(&rows[0])
}
