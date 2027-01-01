//! Registry and snapshot checks over validated names and measured lengths.

use crate::observation::Row;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SNAPSHOT_BYTES: usize = 192 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_snapshot::dependency_rule(same_name, registered, allowed)))]
pub fn dependency_allowed(same_name: bool, registered: bool) -> bool {
    !same_name && registered
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_snapshot::distinct_rule(unique, descriptors, allowed)))]
pub fn registry_names_distinct(unique: usize, descriptors: usize) -> bool {
    unique == descriptors
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures crate::checked_snapshot::registry_size_rule(total, row, next)))]
pub fn add_registry_row(total: usize, row: usize) -> Option<usize> {
    total.checked_add(row)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures crate::checked_snapshot::event_size_rule(payload, framing, allowed)))]
pub fn event_fits(payload: usize, framing: usize) -> bool {
    if framing > MAX_SNAPSHOT_BYTES {
        return false;
    }
    payload <= MAX_SNAPSHOT_BYTES - framing
}

#[cfg_attr(verus_keep_ghost, verus_spec(length => ensures crate::checked_snapshot::framed_length_rule(payload, framing, length)))]
pub fn framed_event_length(payload: usize, framing: usize) -> Option<usize> {
    if !event_fits(payload, framing) {
        return None;
    }
    payload.checked_add(framing)
}

// Rule — Copy exactly the prefix, original payload bytes and suffix in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures crate::checked_snapshot::framing_rule(prefix@, payload@, suffix@, frame@)))]
pub fn frame_event(prefix: &[u8], payload: &[u8], suffix: &[u8], capacity: usize) -> Vec<u8> {
    let mut frame = Vec::with_capacity(capacity);
    frame.extend_from_slice(prefix);
    frame.extend_from_slice(payload);
    frame.extend_from_slice(suffix);
    frame
}

/// Use the publication evidence supplied by the cell. The cell owns the
/// synchronization and the caller supplies the value to retain or return.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires crate::checked_snapshot::publication_projection_available(publication, project), ensures crate::checked_snapshot::publication_projection_rule(publication, project, result)))]
pub fn map_published_snapshot<T, P, F: FnOnce(T) -> P>(
    publication: Option<T>,
    project: F,
) -> Option<P> {
    publication.map(project)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ValueSize {
    Origin,
    OriginList,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures crate::checked_snapshot::value_size_rule(protected, kind, bytes)))]
pub fn row_value_bound(protected: bool, kind: ValueSize) -> usize {
    if protected {
        10
    } else {
        match kind {
            ValueSize::Origin => crate::projection_rules::MAX_ORIGIN,
            ValueSize::OriginList => {
                (crate::projection_rules::MAX_ORIGIN + 3) * crate::projection_rules::MAX_ORIGINS + 2
            }
            ValueSize::Other => 40,
        }
    }
}

// Rule — Include the complete row allowance, both name occurrences and all dependency bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures crate::checked_snapshot::row_bound_rule(name, kind, value, dependencies, bound)))]
pub fn complete_row_bound(
    name: usize,
    kind: usize,
    value: usize,
    dependencies: usize,
) -> Option<usize> {
    let names = name.checked_mul(2)?;
    210usize
        .checked_add(names)?
        .checked_add(kind)?
        .checked_add(value)?
        .checked_add(dependencies)
}

// Rule — Count each row exactly once over the initial metadata allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures crate::checked_snapshot::registry_bound_rule(rows@, bound)))]
pub fn complete_registry_bound(rows: &[usize]) -> Option<usize> {
    let mut bound = Some(1024usize);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            match bound {
                Some(bytes) => bytes as int == 1024 + crate::checked_snapshot::row_size_sum(rows@, index as int),
                None => 1024 + crate::checked_snapshot::row_size_sum(rows@, index as int) > usize::MAX,
            },
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if let Some(bytes) = bound {
            bound = add_registry_row(bytes, rows[index]);
        }
        index += 1;
    }
    let bytes = bound?;
    if event_fits(bytes, 0) {
        Some(bytes)
    } else {
        None
    }
}

/// Retain each original row in its published settings or effects sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(groups => ensures crate::checked_snapshot::row_partition_rule(rows@, groups.0@, groups.1@)))]
pub fn partition_rows(rows: &[Row]) -> (Vec<&Row>, Vec<&Row>) {
    let mut effects = Vec::new();
    let mut settings = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            crate::checked_snapshot::row_sequence(effects@, crate::checked_snapshot::rows_with_effect(rows@.take(index as int), true)),
            crate::checked_snapshot::row_sequence(settings@, crate::checked_snapshot::rows_with_effect(rows@.take(index as int), false)),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if row.effect {
            effects.push(row);
        } else {
            settings.push(row);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = rows@.take(index as int + 1);
            assert(prefix.drop_last() =~= rows@.take(index as int));
            assert(prefix.last() == *row);
            reveal_with_fuel(crate::checked_snapshot::rows_with_effect, 2);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(rows@.take(index as int) =~= rows@); }
    (effects, settings)
}
