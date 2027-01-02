//! Bounds and identity checks for reading a single Home Backup catalog snapshot.
use cma_types::content_digest::order::compare;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("catalog_snapshot_rules_spec.rs");

/// Require a nonzero cursor batch of at most 128 records.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_page_size_rule(requested, result)))]
pub fn catalog_snapshot_page_size(requested: u32) -> Result<u32, &'static str> {
    if (1..=128).contains(&requested) {
        Ok(requested)
    } else {
        Err("catalog_export_invalid_limits")
    }
}

/// A scope entry must be the single collection of that exact name with a binary identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_collection_rule(expected, count, observed_name, observed_type, uuid, result)))]
pub fn catalog_snapshot_collection<'a, T>(
    expected: &str,
    count: usize,
    observed_name: Option<&str>,
    observed_type: Option<&str>,
    uuid: Option<&'a T>,
) -> Result<&'a T, &'static str> {
    match (observed_name, observed_type, uuid) {
        (Some(name), Some(kind), Some(uuid))
            if count == 1 && name == expected && kind == "collection" =>
        {
            Ok(uuid)
        }
        _ => Err("catalog_export_schema_unprepared"),
    }
}

/// Require a new nonempty identity that sorts strictly after the original cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_row_id_rule(previous, observed, result)))]
pub fn catalog_snapshot_row_id<'a>(
    previous: Option<&str>,
    observed: Option<&'a str>,
) -> Result<&'a str, &'static str> {
    let Some(id) = observed else {
        return Err("catalog_export_invalid_identity");
    };
    if id.as_bytes().is_empty() {
        return Err("catalog_export_duplicate_or_unordered_identity");
    }
    if let Some(previous) = previous {
        let left = previous.as_bytes();
        let right = id.as_bytes();
        match compare(left, right) {
            Ordering::Less => {}
            Ordering::Equal => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    use cma_types::content_digest::order::{first_difference, symbol};
                    if lex_less(left@, right@) {
                        let i = choose |i: int| first_difference(left@, right@, i);
                        assert(symbol(left@, i) == symbol(right@, i));
                    }
                }
                return Err("catalog_export_duplicate_or_unordered_identity");
            }
            Ordering::Greater => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    use cma_types::content_digest::order::{first_difference, symbol};
                    if lex_less(left@, right@) {
                        let i = choose |i: int| first_difference(left@, right@, i);
                        let j = choose |j: int| first_difference(right@, left@, j);
                        if i < j {
                            assert(symbol(right@, i) == symbol(left@, i));
                        } else if j < i {
                            assert(symbol(left@, j) == symbol(right@, j));
                        }
                    }
                }
                return Err("catalog_export_duplicate_or_unordered_identity");
            }
        }
    }
    Ok(id)
}

/// Charge each started page, including the final page that observes the cursor's end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_page_charge_rule(total, collection, limit, result)))]
pub fn catalog_snapshot_page_charge(
    total: usize,
    collection: usize,
    limit: usize,
) -> Result<(usize, usize), &'static str> {
    match (total.checked_add(1), collection.checked_add(1)) {
        (Some(total), Some(collection)) if total <= limit => Ok((total, collection)),
        _ => Err("catalog_export_limit_exhausted"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CatalogSnapshotBudget {
    pub rows: usize,
    pub source_bytes: usize,
    pub output_bytes: usize,
}

/// Charge one admitted row and its independently encoded source and output sizes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_row_charge_rule(current, limits, source, output, result)))]
pub fn catalog_snapshot_row_charge(
    current: CatalogSnapshotBudget,
    limits: CatalogSnapshotBudget,
    source: usize,
    output: usize,
) -> Result<CatalogSnapshotBudget, &'static str> {
    match (
        current.rows.checked_add(1),
        current.source_bytes.checked_add(source),
        current.output_bytes.checked_add(output),
    ) {
        (Some(rows), Some(source_bytes), Some(output_bytes))
            if rows <= limits.rows
                && source_bytes <= limits.source_bytes
                && output_bytes <= limits.output_bytes =>
        {
            Ok(CatalogSnapshotBudget {
                rows,
                source_bytes,
                output_bytes,
            })
        }
        _ => Err("catalog_export_limit_exhausted"),
    }
}

/// A receipt can be framed only if the database and collection identity digest agrees on readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_same_scope_rule(initial, observed, result)))]
pub fn catalog_snapshot_same_scope(initial: &str, observed: &str) -> Result<(), &'static str> {
    if initial == observed {
        Ok(())
    } else {
        Err("catalog_export_scope_changed")
    }
}

/// The final encoded envelope counts against the original output limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_size_rule(size, limit, result)))]
pub fn catalog_snapshot_size(size: usize, limit: usize) -> Result<(), &'static str> {
    if size <= limit {
        Ok(())
    } else {
        Err("catalog_export_limit_exhausted")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogSnapshotDefaults {
    pub page_size: u32,
    pub pages: usize,
    pub rows: usize,
    pub source_bytes: usize,
    pub output_bytes: usize,
    pub timeout_seconds: u64,
}

/// Preserve the production read and serialization limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_defaults_rule(result)))]
pub fn catalog_snapshot_defaults() -> CatalogSnapshotDefaults {
    CatalogSnapshotDefaults {
        page_size: 128,
        pages: 4096,
        rows: 100_000,
        source_bytes: 64 * 1024 * 1024,
        output_bytes: crate::catalog_export_command_rules::MAX_CATALOG_OUTPUT,
        timeout_seconds: 60,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogSnapshotCursor {
    pub snapshot_session: bool,
    pub key: &'static str,
    pub direction: i32,
    pub locale: &'static str,
    pub hint: &'static str,
    pub cursor_seconds: u64,
    pub metadata_batch: i32,
    pub metadata_milliseconds: i32,
}

/// Retain one snapshot session and the exact index and collation used by each read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_cursor_rule(result)))]
pub fn catalog_snapshot_cursor() -> CatalogSnapshotCursor {
    CatalogSnapshotCursor {
        snapshot_session: true,
        key: "_id",
        direction: 1,
        locale: "simple",
        hint: "_id_",
        cursor_seconds: 5,
        metadata_batch: 2,
        metadata_milliseconds: 5000,
    }
}

/// Accept the original successful schema or listCollections reply.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_schema_reply_rule(observed, result)))]
pub fn catalog_snapshot_schema_reply<T>(observed: Option<T>) -> Result<T, &'static str> {
    match observed {
        Some(value) => Ok(value),
        None => Err("catalog_export_schema_unprepared"),
    }
}

/// Before reading, require an observed and present Sandbox index inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_index_rule(observed, result)))]
pub fn catalog_snapshot_index(observed: Option<bool>) -> Result<(), &'static str> {
    if observed == Some(true) {
        Ok(())
    } else {
        Err("catalog_export_schema_unprepared")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogSnapshotInitial {
    pub pages: usize,
    pub charges: CatalogSnapshotBudget,
    pub predecessor: Option<&'static str>,
}

/// Start a new snapshot with empty charges and no predecessor from any earlier read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_initial_rule(result)))]
pub fn catalog_snapshot_initial() -> CatalogSnapshotInitial {
    CatalogSnapshotInitial {
        pages: 0,
        charges: CatalogSnapshotBudget {
            rows: 0,
            source_bytes: 0,
            output_bytes: 0,
        },
        predecessor: None,
    }
}

/// Only actual end of cursor closes a collection. A driver error must not produce partial evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_cursor_item_rule(observed, result)))]
pub fn catalog_snapshot_cursor_item<R, E>(
    observed: Option<Result<R, E>>,
) -> Result<Option<R>, &'static str> {
    match observed {
        Some(Ok(row)) => Ok(Some(row)),
        Some(Err(_)) => Err("catalog_export_read_failed"),
        None => Ok(None),
    }
}

/// Keep the actual snapshot cut or fail before constructing an export receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_cut_rule(observed, result)))]
pub fn catalog_snapshot_cut<T>(observed: Option<T>) -> Result<T, &'static str> {
    match observed {
        Some(time) => Ok(time),
        None => Err("catalog_export_snapshot_unavailable"),
    }
}
