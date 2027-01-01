use crate::writable_shape::cold_pool_numeric_rank;
use vstd::string::StringSliceAdditionalSpecFns;
verus! {

/// The configuration that counts for a stored target.
pub open spec fn stored_fit(row: StoredShape<'_>) -> Option<ShapeFit> {
    if row.configuration is Some { row.configuration } else { row.binding }
}

pub open spec fn fits_request(row: StoredShape<'_>) -> bool {
    stored_fit(row) is Some && stored_fit(row)->0.same_shape && stored_fit(row)->0.same_policy
}

pub open spec fn stored_generation(row: StoredShape<'_>) -> u64 {
    stored_fit(row)->0.generation
}

pub open spec fn serves_lane(lane: WarmPoolLane, row: StoredShape<'_>) -> bool {
    fits_request(row) && ((lane is Agent && row.lane is Agent) || (lane is Machine && row.lane is Machine))
        && (row.status is Active || row.status is Preparing)
}

pub open spec fn selected_default(lane: WarmPoolLane, selected: Option<&str>, row: StoredShape<'_>) -> bool {
    serves_lane(lane, row) && row.mode is LaneDefault && row.replicas > 0
        && (selected matches Some(id) && id@ == row.pool_id@)
}

pub open spec fn cold_target(lane: WarmPoolLane, row: StoredShape<'_>) -> bool {
    serves_lane(lane, row) && row.mode is OnDemandCold
}

pub open spec fn leaving_target(lane: WarmPoolLane, row: StoredShape<'_>) -> bool {
    fits_request(row) && ((lane is Agent && row.lane is Agent) || (lane is Machine && row.lane is Machine))
        && row.mode is OnDemandCold && (row.status is Draining || row.status is Removing)
}

/// An active target before a preparing one, then the higher generation, then the later ID.
pub open spec fn outranks(row: StoredShape<'_>, other: StoredShape<'_>) -> bool {
    let rank = cold_pool_numeric_rank(row.status is Active, stored_generation(row));
    let other_rank = cold_pool_numeric_rank(other.status is Active, stored_generation(other));
    rank > other_rank || (rank == other_rank
        && crate::text_order::text_before(other.pool_id.spec_bytes(), row.pool_id.spec_bytes()))
}

pub open spec fn best_cold(lane: WarmPoolLane, rows: Seq<StoredShape<'_>>, at: int) -> bool {
    0 <= at < rows.len() && cold_target(lane, rows[at])
        && forall |i: int| 0 <= i < rows.len() && cold_target(lane, #[trigger] rows[i]) ==> !outranks(rows[i], rows[at])
}

pub open spec fn highest_generation(rows: Seq<StoredShape<'_>>, at: int) -> bool {
    0 <= at < rows.len() && fits_request(rows[at])
        && forall |i: int| 0 <= i < rows.len() && fits_request(#[trigger] rows[i]) ==> stored_generation(rows[i]) <= stored_generation(rows[at])
}

pub open spec fn no_selected_default(lane: WarmPoolLane, selected: Option<&str>, rows: Seq<StoredShape<'_>>) -> bool {
    forall |i: int| 0 <= i < rows.len() ==> !selected_default(lane, selected, #[trigger] rows[i])
}

pub open spec fn no_cold(lane: WarmPoolLane, rows: Seq<StoredShape<'_>>) -> bool {
    forall |i: int| 0 <= i < rows.len() ==> !cold_target(lane, #[trigger] rows[i])
}

pub open spec fn no_leaving(lane: WarmPoolLane, rows: Seq<StoredShape<'_>>) -> bool {
    forall |i: int| 0 <= i < rows.len() ==> !leaving_target(lane, #[trigger] rows[i])
}

pub open spec fn nothing_occupied(rows: Seq<StoredShape<'_>>) -> bool {
    forall |i: int| 0 <= i < rows.len() ==> !fits_request(#[trigger] rows[i])
}

/// What one more target changes in each part of the answer.
pub open spec fn one_more_target(lane: WarmPoolLane, rows: Seq<StoredShape<'_>>, row: StoredShape<'_>) -> bool {
    let next = rows.push(row);
    let last = rows.len() as int;
    &&& forall |at: int| #[trigger] best_cold(lane, rows, at)
        ==> best_cold(lane, next, if cold_target(lane, row) && outranks(row, rows[at]) { last } else { at })
    &&& no_cold(lane, rows) && cold_target(lane, row) ==> best_cold(lane, next, last)
    &&& no_cold(lane, rows) && !cold_target(lane, row) ==> no_cold(lane, next)
    &&& forall |at: int| #[trigger] highest_generation(rows, at)
        ==> highest_generation(next, if fits_request(row) && stored_generation(row) >= stored_generation(rows[at]) { last } else { at })
    &&& nothing_occupied(rows) && fits_request(row) ==> highest_generation(next, last)
    &&& nothing_occupied(rows) && !fits_request(row) ==> nothing_occupied(next)
    &&& !no_leaving(lane, next) <==> !no_leaving(lane, rows) || leaving_target(lane, row)
}

/// The carried state is exactly what the targets read so far give.
pub closed spec fn shape_scan_holds(
    scan: WritableShapeScan<'_>, lane: WarmPoolLane, selected: Option<&str>, rows: Seq<StoredShape<'_>>,
) -> bool {
    &&& scan.lane == lane && scan.selected == selected
    &&& no_selected_default(lane, selected, rows)
    &&& match scan.cold {
        None => no_cold(lane, rows),
        Some((active, generation, id)) => exists |at: int| #[trigger] best_cold(lane, rows, at)
            && active == rows[at].status is Active && generation == stored_generation(rows[at]) && id@ == rows[at].pool_id@,
    }
    &&& scan.transitioning == !no_leaving(lane, rows)
    &&& match scan.occupied {
        None => nothing_occupied(rows),
        Some(generation) => exists |at: int| #[trigger] highest_generation(rows, at) && generation == stored_generation(rows[at]),
    }
}

/// The whole answer over a cursor that has ended.
pub open spec fn shape_choice(
    lane: WarmPoolLane, selected: Option<&str>, rows: Seq<StoredShape<'_>>, answer: WritablePoolShape,
) -> bool {
    &&& no_selected_default(lane, selected, rows)
    &&& match answer {
        WritablePoolShape::Live { pool_id, active } => exists |at: int| #[trigger] best_cold(lane, rows, at)
            && pool_id@ == rows[at].pool_id@ && active == rows[at].status is Active,
        WritablePoolShape::Transitioning => no_cold(lane, rows) && !no_leaving(lane, rows),
        WritablePoolShape::Absent { next_generation } => no_cold(lane, rows) && no_leaving(lane, rows)
            && ((nothing_occupied(rows) && next_generation == 0)
                || exists |at: int| #[trigger] highest_generation(rows, at)
                    && next_generation == if stored_generation(rows[at]) < u64::MAX { (stored_generation(rows[at]) + 1) as u64 } else { u64::MAX }),
    }
}

pub open spec fn shape_scan_start_rule(
    lane: WarmPoolLane, selected: Option<&str>, scan: WritableShapeScan<'_>,
) -> bool {
    shape_scan_holds(scan, lane, selected, Seq::<StoredShape<'_>>::empty())
}

pub open spec fn shape_scan_step_rule(
    before: WritableShapeScan<'_>, row: StoredShape<'_>, step: WritableShapeStep<'_>,
) -> bool {
    forall |lane: WarmPoolLane, selected: Option<&str>, rows: Seq<StoredShape<'_>>|
        #[trigger] shape_scan_holds(before, lane, selected, rows) ==> match step {
            WritableShapeStep::Found(WritablePoolShape::Live { pool_id, active }) =>
                selected_default(lane, selected, row)
                && pool_id@ == row.pool_id@
                && active == row.status is Active,
            WritableShapeStep::Found(_) => false,
            WritableShapeStep::Read(next) => !selected_default(lane, selected, row)
                && shape_scan_holds(next, lane, selected, rows.push(row)),
        }
}

pub open spec fn shape_scan_finish_rule(scan: WritableShapeScan<'_>, answer: WritablePoolShape) -> bool {
    forall |lane: WarmPoolLane, selected: Option<&str>, rows: Seq<StoredShape<'_>>|
        #[trigger] shape_scan_holds(scan, lane, selected, rows) ==> shape_choice(lane, selected, rows, answer)
}

}
