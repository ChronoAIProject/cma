//! Registry and snapshot checks over validated names and measured lengths.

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
