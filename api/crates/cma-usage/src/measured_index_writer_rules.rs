//! Admission rules for measured registry writes.

use crate::measured_index_reader_rules::{measured_index_count_read, measured_index_first_occurrence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_writer_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    measured_index_write_increment_rule(current, next)
))]
pub fn measured_index_write_increment(current: u64) -> Option<u64> {
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    measured_index_replay_permit_rule(shard, permit, matches)
))]
pub fn measured_index_replay_permit(shard: Option<u8>, permit: Option<u8>) -> bool {
    shard.is_some() == permit.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermitDirectoryWrite {
    Retain,
    ReadProjection,
    ReadSegments,
    Initialize,
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_permit_directory_write_rule(retained, projection, segments, plan)
))]
pub fn measured_index_permit_directory_write(
    retained: bool,
    projection: Option<bool>,
    segments: Option<bool>,
) -> PermitDirectoryWrite {
    if retained {
        return PermitDirectoryWrite::Retain;
    }
    match (projection, segments) {
        (None, _) => PermitDirectoryWrite::ReadProjection,
        (Some(true), _) | (Some(false), Some(true)) => PermitDirectoryWrite::Corrupt,
        (Some(false), None) => PermitDirectoryWrite::ReadSegments,
        (Some(false), Some(false)) => PermitDirectoryWrite::Initialize,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedShardWrite {
    Use,
    Corrupt,
    Sealed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_shard_write_rule(preferred, observed, sealed, plan)
))]
pub fn measured_index_shard_write(preferred: u8, observed: u8, sealed: bool) -> IndexedShardWrite {
    if observed != preferred {
        IndexedShardWrite::Corrupt
    } else if sealed {
        IndexedShardWrite::Sealed
    } else {
        IndexedShardWrite::Use
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedProjectionWrite {
    SeriesManifest,
    HourDirectory,
    DayDirectory,
    ProjectionRow,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_projection_write_order_rule(plan)
))]
pub fn measured_index_projection_write_order() -> [IndexedProjectionWrite; 4] {
    [
        IndexedProjectionWrite::SeriesManifest,
        IndexedProjectionWrite::HourDirectory,
        IndexedProjectionWrite::DayDirectory,
        IndexedProjectionWrite::ProjectionRow,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedShardedEffect {
    RegisterDay,
    ReservePermit,
    InsertProjection,
    PublishRoot,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_sharded_write_order_rule(plan)
))]
pub fn measured_index_sharded_write_order() -> [IndexedShardedEffect; 4] {
    [
        IndexedShardedEffect::RegisterDay,
        IndexedShardedEffect::ReservePermit,
        IndexedShardedEffect::InsertProjection,
        IndexedShardedEffect::PublishRoot,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires (retained as int + 1 <= limit as int) ==> measured_index_single_answer_ready(insert),
    ensures measured_index_writer_admit_projection_rule(retained, limit, insert, allowed)
))]
pub fn measured_index_writer_admit_projection<T, E, Insert: FnOnce() -> Result<Option<T>, E>>(
    retained: usize,
    limit: usize,
    insert: Insert,
) -> Result<bool, E> {
    if !measured_index_count_read(retained, 1, limit).within_limit {
        return Ok(false);
    }
    let previous = insert()?;
    Ok(measured_index_first_occurrence(previous.as_ref()))
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires
        hour.is_some() ==> measured_index_single_answer_ready(scope),
        hour.is_some() && measured_index_single_answer(scope, Ok(true))
            ==> measured_index_single_answer_ready(leaf),
    ensures measured_index_writer_reconcile_path_rule(hour, scope, leaf, accepted),
))]
pub fn measured_index_writer_reconcile_path<E, Scope, Leaf>(
    hour: Option<&str>,
    scope: Scope,
    leaf: Leaf,
) -> Result<bool, E>
where
    Scope: FnOnce() -> Result<bool, E>,
    Leaf: FnOnce() -> Result<bool, E>,
{
    if hour.is_none() || !scope()? {
        return Ok(false);
    }
    leaf()
}
