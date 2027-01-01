//! Which stored pool serves a direct Create: one answer over every target of the requested image.

use crate::{
    warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus},
    writable_shape::{
        finish_writable_pool, observe_occupied_pool_generation, plan_writable_shape_row,
        prefer_cold_pool, WritablePoolShape, WritableShapeRow,
    },
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("writable_shape_scan_spec.rs");

/// What one stored pool configuration says about the requested shape.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ShapeFit {
    pub generation: u64,
    pub same_shape: bool,
    pub same_policy: bool,
}

/// One stored target of the requested image, as the choice reads it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StoredShape<'a> {
    /// The recorded configuration. The binding counts only when there is none.
    pub configuration: Option<ShapeFit>,
    pub binding: Option<ShapeFit>,
    pub lane: WarmPoolLane,
    pub mode: WarmPoolMode,
    pub status: WarmPoolStatus,
    pub replicas: u32,
    pub pool_id: &'a str,
}

/// The answer so far over all targets read. Each step takes it and gives the next one, so a reader cannot drop a part of it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
#[must_use]
pub struct WritableShapeScan<'a> {
    lane: WarmPoolLane,
    selected: Option<&'a str>,
    cold: Option<(bool, u64, String)>,
    transitioning: bool,
    occupied: Option<u64>,
}

/// What follows from one more target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
#[must_use]
pub enum WritableShapeStep<'a> {
    /// The selected default. No further target is read.
    Found(WritablePoolShape),
    Read(WritableShapeScan<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<'a> WritableShapeScan<'a> {
    /// Rule — Before the first target nothing is found, no transition is seen and no generation is occupied.
    #[cfg_attr(verus_keep_ghost, verus_spec(scan =>
        ensures shape_scan_start_rule(lane, selected, scan),
    ))]
    pub fn start(lane: WarmPoolLane, selected: Option<&'a str>) -> Self {
        Self {
            lane,
            selected,
            cold: None,
            transitioning: false,
            occupied: None,
        }
    }

    /// Take in the next target of the cursor.
    /// Rule — Stop at the selected default. Otherwise carry the best cold target, any transition and the highest generation over every target read.
    #[cfg_attr(verus_keep_ghost, verus_spec(step =>
        ensures shape_scan_step_rule(self, row, step),
    ))]
    pub fn read(self, row: StoredShape<'_>) -> WritableShapeStep<'a> {
        // What one more target changes in the answer over the targets, whatever the carried state is.
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            /// A text before a second one, which is before a third one, is before the third one.
            proof fn text_order_goes_on(low: Seq<u8>, mid: Seq<u8>, high: Seq<u8>)
                requires
                    crate::text_order::text_before(low, mid),
                    crate::text_order::text_before(mid, high),
                ensures
                    crate::text_order::text_before(low, high),
            {
                if mid.len() < high.len() && crate::text_order::same_beginning(mid, high, mid.len() as int) {
                    if low.len() < mid.len() && crate::text_order::same_beginning(low, mid, low.len() as int) {
                        assert(crate::text_order::same_beginning(low, high, low.len() as int));
                    } else {
                        let i = choose |i: int| #[trigger] crate::text_order::first_difference(low, mid, i) && low[i] < mid[i];
                        assert(crate::text_order::first_difference(low, high, i));
                    }
                } else {
                    let j = choose |j: int| #[trigger] crate::text_order::first_difference(mid, high, j) && mid[j] < high[j];
                    if low.len() < mid.len() && crate::text_order::same_beginning(low, mid, low.len() as int) {
                        if j < low.len() {
                            assert(crate::text_order::first_difference(low, high, j));
                        } else {
                            assert(crate::text_order::same_beginning(low, high, low.len() as int));
                        }
                    } else {
                        let i = choose |i: int| #[trigger] crate::text_order::first_difference(low, mid, i) && low[i] < mid[i];
                        if i <= j {
                            assert(crate::text_order::first_difference(low, high, i));
                        } else {
                            assert(crate::text_order::first_difference(low, high, j));
                        }
                    }
                }
            }

            assert forall |l: WarmPoolLane, s: Option<&str>, rows: Seq<StoredShape<'_>>|
                #[trigger] shape_scan_holds(self, l, s, rows)
                implies one_more_target(l, rows, row) by {
                let next = rows.push(row);
                let last = rows.len() as int;
                assert(next[last] == row);
                assert(forall |i: int| 0 <= i < last ==> #[trigger] next[i] == rows[i]);
                assert forall |at: int| #[trigger] best_cold(l, rows, at)
                    implies best_cold(l, next, if cold_target(l, row) && outranks(row, rows[at]) { last } else { at }) by {
                    assert(next[at] == rows[at]);
                    if cold_target(l, row) && outranks(row, rows[at]) {
                        assert forall |i: int| 0 <= i < next.len() && cold_target(l, #[trigger] next[i])
                            implies !outranks(next[i], next[last]) by {
                            if i < last {
                                assert(next[i] == rows[i]);
                                let (low, mid, high) = (rows[at].pool_id.spec_bytes(), row.pool_id.spec_bytes(), rows[i].pool_id.spec_bytes());
                                if crate::text_order::text_before(low, mid) && crate::text_order::text_before(mid, high) {
                                    text_order_goes_on(low, mid, high);
                                }
                            }
                        }
                    }
                }
                assert forall |at: int| #[trigger] highest_generation(rows, at)
                    implies highest_generation(next, if fits_request(row) && stored_generation(row) >= stored_generation(rows[at]) { last } else { at }) by {
                    assert(next[at] == rows[at]);
                }
                if !no_leaving(l, rows) {
                    let at = choose |at: int| 0 <= at < rows.len() && leaving_target(l, #[trigger] rows[at]);
                    assert(leaving_target(l, next[at]));
                }
                if leaving_target(l, row) {
                    assert(leaving_target(l, next[last]));
                }
            }
        }
        let stored = match row.configuration {
            Some(fit) => Some(fit),
            None => row.binding,
        };
        let fit = match stored {
            Some(fit) if fit.same_shape && fit.same_policy => fit,
            _ => return WritableShapeStep::Read(self),
        };
        let Self {
            lane,
            selected,
            mut cold,
            mut transitioning,
            occupied,
        } = self;
        // The physical generation namespace is shared even by rows we cannot claim.
        let occupied = Some(observe_occupied_pool_generation(occupied, fit.generation));
        match plan_writable_shape_row(
            lane,
            row.lane,
            row.mode,
            row.status,
            row.replicas,
            row.pool_id,
            selected,
        ) {
            WritableShapeRow::SelectedDefault { active } => {
                return WritableShapeStep::Found(WritablePoolShape::Live {
                    pool_id: row.pool_id.to_owned(),
                    active,
                });
            }
            WritableShapeRow::Cold { active } => {
                let previous = match &cold {
                    Some((active, generation, id)) => Some((*active, *generation, id.as_str())),
                    None => None,
                };
                if prefer_cold_pool((active, fit.generation, row.pool_id), previous) {
                    cold = Some((active, fit.generation, row.pool_id.to_owned()));
                }
            }
            WritableShapeRow::Transitioning => transitioning = true,
            WritableShapeRow::Ignore => {}
        }
        WritableShapeStep::Read(Self {
            lane,
            selected,
            cold,
            transitioning,
            occupied,
        })
    }

    /// The answer when the cursor has no further target.
    /// Rule — Give the best cold target of all targets, else the transition, else the generation after the highest one.
    #[cfg_attr(verus_keep_ghost, verus_spec(answer =>
        ensures shape_scan_finish_rule(self, answer),
    ))]
    pub fn finish(self) -> WritablePoolShape {
        finish_writable_pool(self.cold, self.transitioning, self.occupied)
    }
}
