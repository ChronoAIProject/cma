//! Traversal order and logical charges for held source inventories.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_walk_spec.rs");


/// Resource tags decoded from a cleanup key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupKey {
    Home,
    Process,
    Worktree,
    Skill,
}

/// Source tables in audit order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Operations,
    Authority,
    Cleanup,
    Scopes,
    Processes,
}

/// Walk every source table once in primary audit order and stop after processes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures following_table_rule(kind, result)))]
pub fn following_table(kind: Kind) -> Option<Kind> {
    match kind {
        Kind::Operations => Some(Kind::Authority),
        Kind::Authority => Some(Kind::Cleanup),
        Kind::Cleanup => Some(Kind::Scopes),
        Kind::Scopes => Some(Kind::Processes),
        Kind::Processes => None,
    }
}

/// Only the exhausted process table permits the final accounting check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finish_inventory_rule(kind, more, result)))]
pub fn finish_inventory(kind: Kind, more: bool) -> bool {
    !more && matches!(kind, Kind::Processes)
}

/// Only a zero-length continuation starts below every SQLite blob.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_scope_rule(length, result)))]
pub fn initial_scope(length: usize) -> bool {
    length == 0
}

/// Only the scope counters have a single-column primary key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_only_rule(kind, result)))]
pub fn scope_only(kind: Kind) -> bool {
    matches!(kind, Kind::Scopes)
}

/// A decoded resource needs at least one retained authority record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_present_rule(count, result)))]
pub fn authority_present(count: usize) -> bool {
    count != 0
}

/// Charge scope, identifier, identity and optional record plus eight status bytes and one flag, capped at machine capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_width_rule(scope, key, identity, record, result)))]
pub fn operation_width(scope: usize, key: usize, identity: usize, record: usize) -> usize {
    scope.saturating_add(key).saturating_add(identity).saturating_add(record).saturating_add(9)
}

/// Charge the key, high fence and each retained record independently up to machine capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_width_rule(scope, key, high, present, first, last, result)))]
pub fn authority_width(scope: usize, key: usize, high: usize, present: usize, first: usize, last: usize) -> usize {
    scope.saturating_add(key).saturating_add(high).saturating_add(present).saturating_add(first).saturating_add(last)
}

/// Include the single availability byte with the scope and resource up to machine capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_width_rule(scope, resource, result)))]
pub fn cleanup_width(scope: usize, resource: usize) -> usize {
    scope.saturating_add(resource).saturating_add(1)
}

/// Include both eight-byte scope counters in the source charge up to machine capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_width_rule(scope, result)))]
pub fn scope_width(scope: usize) -> usize {
    scope.saturating_add(16)
}

/// Include both path spellings, the agent and its generation exactly once up to machine capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_width_rule(scope, agent, cwd, home, result)))]
pub fn process_width(scope: usize, agent: usize, cwd: usize, home: usize) -> usize {
    scope.saturating_add(agent).saturating_add(cwd).saturating_add(home)
}

/// Only a worktree, home or process can carry its own cleanup credit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_owner_rule(kind, result)))]
pub fn cleanup_owner(kind: CleanupKey) -> bool {
    !matches!(kind, CleanupKey::Skill)
}

/// Begin the next source page strictly before thirty elapsed seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_time_rule(elapsed, result)))]
pub fn scan_time(elapsed: u128) -> bool {
    elapsed < 30_000_000_000
}

/// Accept a wire snapshot through the configured byte ceiling before computing the digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selection_size_limit_rule(length, maximum, result)))]
pub fn selection_size_limit(length: usize, maximum: usize) -> bool {
    length <= maximum
}

/// A skill removal requires the parent home at generation zero. Other resources retain the observed scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_scope_rule(generation, kind, result)))]
pub fn resource_scope(generation: u64, kind: CleanupKey) -> u64 {
    if matches!(kind, CleanupKey::Skill) { 0 } else { generation }
}
