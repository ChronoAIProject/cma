use crate::measured_index_reader_rules::{measured_index_single_answer, measured_index_single_answer_ready};

verus! {

pub open spec fn measured_index_write_increment_rule(current: u64, next: Option<u64>) -> bool {
    &&& (next.is_some() == (current < u64::MAX))
    &&& (next matches Some(value) ==> value as int == current as int + 1)
}

pub open spec fn measured_index_replay_permit_rule(
    shard: Option<u8>, permit: Option<u8>, matches: bool,
) -> bool {
    matches == ((shard == None) == (permit == None))
}

pub open spec fn measured_index_permit_directory_write_rule(
    retained: bool, projection: Option<bool>, segments: Option<bool>, plan: PermitDirectoryWrite,
) -> bool {
    &&& ((plan is Retain) == retained)
    &&& ((plan is ReadProjection) == (!retained && projection == None))
    &&& ((plan is ReadSegments) == (!retained && projection == Some(false) && segments == None))
    &&& ((plan is Initialize) == (!retained && projection == Some(false) && segments == Some(false)))
    &&& ((plan is Corrupt) == (!retained
        && (projection == Some(true) || (projection == Some(false) && segments == Some(true)))))
}

pub open spec fn measured_index_shard_write_rule(
    preferred: u8, observed: u8, sealed: bool, plan: IndexedShardWrite,
) -> bool {
    &&& ((plan is Corrupt) == (observed != preferred))
    &&& ((plan is Sealed) == (observed == preferred && sealed))
    &&& ((plan is Use) == (observed == preferred && !sealed))
}

pub open spec fn measured_index_projection_write_order_rule(plan: [IndexedProjectionWrite; 4]) -> bool {
    plan@ =~= seq![
        IndexedProjectionWrite::SeriesManifest, IndexedProjectionWrite::HourDirectory,
        IndexedProjectionWrite::DayDirectory, IndexedProjectionWrite::ProjectionRow,
    ]
}

pub open spec fn measured_index_sharded_write_order_rule(plan: [IndexedShardedEffect; 4]) -> bool {
    plan@ =~= seq![
        IndexedShardedEffect::RegisterDay, IndexedShardedEffect::ReservePermit,
        IndexedShardedEffect::InsertProjection, IndexedShardedEffect::PublishRoot,
    ]
}
#[verifier::prophetic]
pub open spec fn measured_index_writer_admit_projection_rule<T, E, Insert: FnOnce() -> Result<Option<T>, E>>(
    retained: usize, limit: usize, insert: Insert, allowed: Result<bool, E>,
) -> bool {
    if retained as int + 1 > limit as int {
        allowed == Ok(false)
    } else {
        exists |outcome: Result<Option<T>, E>| #[trigger] measured_index_single_answer(insert, outcome)
            && match outcome {
                Ok(prior) => allowed == Ok(prior.is_none()),
                Err(error) => allowed == Err(error),
            }
    }
}

#[verifier::prophetic]
pub open spec fn measured_index_writer_reconcile_path_rule<
    E, Scope: FnOnce() -> Result<bool, E>, Leaf: FnOnce() -> Result<bool, E>,
>(
    hour: Option<&str>, scope: Scope, leaf: Leaf, accepted: Result<bool, E>,
) -> bool {
    if hour.is_none() {
        accepted == Ok(false)
    } else {
        exists |discovered: Result<bool, E>| #[trigger] measured_index_single_answer(scope, discovered)
            && match discovered {
                Ok(true) => measured_index_single_answer(leaf, accepted),
                Ok(false) => accepted == Ok(false),
                Err(error) => accepted == Err(error),
            }
    }
}
}
