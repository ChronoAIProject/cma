//! Generation selection and authority for the indexed custody store.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_root_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedGenerationRead {
    Legacy(u64),
    Sharded(u64),
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    measured_index_select_generation_rule(generation, version, read)
))]
pub fn measured_index_select_generation(
    generation: Option<i64>,
    version: Option<i64>,
) -> IndexedGenerationRead {
    match (generation, version) {
        (Some(generation), Some(1)) if generation >= 0 =>
            IndexedGenerationRead::Legacy(generation as u64),
        (Some(generation), Some(2)) if generation >= 0 =>
            IndexedGenerationRead::Sharded(generation as u64),
        _ => IndexedGenerationRead::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_epoch_rule(envelope, payload, retained_floor, local_floor, same)
))]
pub fn measured_index_same_epoch(
    envelope: u64,
    payload: u64,
    retained_floor: &str,
    local_floor: &str,
) -> bool {
    envelope == payload && retained_floor == local_floor
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    measured_index_ready_generation_rule(generation, ready, selected)
))]
pub fn measured_index_ready_generation(generation: u64, ready: bool) -> Option<u64> {
    if ready {
        Some(generation)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedStoredRoot<Legacy, Sharded> {
    Legacy(Legacy),
    Sharded(Sharded),
}

#[cfg_attr(verus_keep_ghost, verus_spec(legacy => ensures
    measured_index_legacy_root_rule(root, legacy)
))]
pub fn measured_index_legacy_root<L, S>(root: IndexedStoredRoot<L, S>) -> Option<L> {
    match root {
        IndexedStoredRoot::Legacy(legacy) => Some(legacy),
        IndexedStoredRoot::Sharded(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedManifestRead<'a, T> {
    Open { row: T, digest: &'a str },
    Empty,
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    measured_index_manifest_read_rule(row, expected, read)
))]
pub fn measured_index_manifest_read<T>(
    row: Option<T>,
    expected: Option<&str>,
) -> IndexedManifestRead<'_, T> {
    match (row, expected) {
        (Some(row), Some(digest)) => IndexedManifestRead::Open { row, digest },
        (None, None) => IndexedManifestRead::Empty,
        _ => IndexedManifestRead::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedManifestWrite<'a> {
    Insert,
    Replace { id: &'a str, generation: u64, version: i64, previous: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures
    measured_index_manifest_write_rule(id, generation, version, previous, write)
))]
pub fn measured_index_manifest_write<'a>(
    id: &'a str,
    generation: u64,
    version: i64,
    previous: Option<&'a str>,
) -> IndexedManifestWrite<'a> {
    match previous {
        Some(previous) => IndexedManifestWrite::Replace { id, generation, version, previous },
        None => IndexedManifestWrite::Insert,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures
    measured_index_root_exists_rule(root, present)
))]
pub fn measured_index_root_exists<T>(root: Option<&T>) -> bool {
    root.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    measured_index_root_error_rule(observed, unavailable, selected)
))]
pub fn measured_index_root_error<E>(observed: Option<E>, unavailable: E) -> E {
    match observed {
        Some(error) => error,
        None => unavailable,
    }
}
