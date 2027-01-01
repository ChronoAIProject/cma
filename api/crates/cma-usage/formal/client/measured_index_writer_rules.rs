use cma_usage::measured_index_writer_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_write_increment() {
    let initial = measured_index_write_increment(0);
    let ceiling = measured_index_write_increment(u64::MAX - 1);
    let overflow = measured_index_write_increment(u64::MAX);
    assert(initial == Some(1u64) && ceiling == Some(u64::MAX) && overflow.is_none()); // checks measured_index_write_increment_rule as measured_index_write_increment with measured_index_writer_rules::check_write_increment in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}

pub fn check_replay_permit() {
    let legacy = measured_index_replay_permit(None, None);
    let sharded = measured_index_replay_permit(Some(3), Some(7));
    let missing = measured_index_replay_permit(Some(3), None);
    let wrong_mode = measured_index_replay_permit(None, Some(7));
    assert(legacy && sharded && !missing && !wrong_mode); // checks measured_index_replay_permit_rule as measured_index_replay_permit with measured_index_writer_rules::check_replay_permit in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}

pub fn check_permit_directory_write() {
    let retained = measured_index_permit_directory_write(true, None, None);
    let unknown = measured_index_permit_directory_write(false, None, None);
    let next = measured_index_permit_directory_write(false, Some(false), None);
    let projection = measured_index_permit_directory_write(false, Some(true), None);
    let segments = measured_index_permit_directory_write(false, Some(false), Some(true));
    let initialize = measured_index_permit_directory_write(false, Some(false), Some(false));
    assert(retained is Retain && unknown is ReadProjection && next is ReadSegments && projection is Corrupt && segments is Corrupt && initialize is Initialize); // checks measured_index_permit_directory_write_rule as measured_index_permit_directory_write with measured_index_writer_rules::check_permit_directory_write in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}

pub fn check_shard_write() {
    let live = measured_index_shard_write(3, 3, false);
    let retired = measured_index_shard_write(3, 3, true);
    let bad = measured_index_shard_write(3, 4, false);
    let both = measured_index_shard_write(3, 4, true);
    assert(live is Use && retired is Sealed && bad is Corrupt && both is Corrupt); // checks measured_index_shard_write_rule as measured_index_shard_write with measured_index_writer_rules::check_shard_write in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}

pub fn check_projection_write_order() {
    let plan = measured_index_projection_write_order();
    assert(plan[0] is SeriesManifest && plan[1] is HourDirectory && plan[2] is DayDirectory && plan[3] is ProjectionRow); // checks measured_index_projection_write_order_rule as measured_index_projection_write_order with measured_index_writer_rules::check_projection_write_order in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}

pub fn check_sharded_write_order() {
    let plan = measured_index_sharded_write_order();
    assert(plan[0] is RegisterDay && plan[1] is ReservePermit && plan[2] is InsertProjection && plan[3] is PublishRoot); // checks measured_index_sharded_write_order_rule as measured_index_sharded_write_order with measured_index_writer_rules::check_sharded_write_order in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}
pub fn check_projection_admission() {
    let full = measured_index_writer_admit_projection(5, 5,
        || -> (result: Result<Option<u8>, u8>) requires false ensures result == Ok(None) { Ok(None) });
    let new = measured_index_writer_admit_projection(4, 5,
        || -> (result: Result<Option<u8>, u8>) ensures result == Ok(None) { Ok(None) });
    let duplicate = measured_index_writer_admit_projection(4, 5,
        || -> (result: Result<Option<u8>, u8>) ensures result == Ok(Some(1u8)) { Ok(Some(1)) });
    let failed = measured_index_writer_admit_projection(4, 5,
        || -> (result: Result<Option<u8>, u8>) ensures result == Err(9) { Err(9) });
    assert(full == Ok(false) && new == Ok(true) && duplicate == Ok(false) && failed == Err(9)); // checks measured_index_writer_admit_projection_rule as measured_index_writer_admit_projection with measured_index_writer_rules::check_projection_admission in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}

pub fn check_reconcile_path() {
    let missing = measured_index_writer_reconcile_path(None,
        || -> (result: Result<bool, u8>) requires false ensures result == Ok(true) { Ok(true) },
        || -> (result: Result<bool, u8>) requires false ensures result == Ok(true) { Ok(true) });
    let foreign = measured_index_writer_reconcile_path(Some("digest"),
        || -> (result: Result<bool, u8>) ensures result == Ok(false) { Ok(false) },
        || -> (result: Result<bool, u8>) requires false ensures result == Ok(true) { Ok(true) });
    let decode_error = measured_index_writer_reconcile_path(Some("digest"),
        || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) },
        || -> (result: Result<bool, u8>) ensures result == Err(5) { Err(5) });
    let equal = measured_index_writer_reconcile_path(Some("digest"),
        || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) },
        || -> (result: Result<bool, u8>) ensures result == Ok(true) { Ok(true) });
    assert(missing == Ok(false) && foreign == Ok(false) && decode_error == Err(5) && equal == Ok(true)); // checks measured_index_writer_reconcile_path_rule as measured_index_writer_reconcile_path with measured_index_writer_rules::check_reconcile_path in measured_index_boundary::indexed_writer_preserves_refusals_and_write_order
}
}
