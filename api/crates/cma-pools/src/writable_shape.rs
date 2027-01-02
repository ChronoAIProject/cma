//! Admission of an already shape-matched warm pool row into direct Create routing.

use crate::{
    text_order::text_after,
    warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("writable_shape_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WritableShapeRow {
    SelectedDefault { active: bool },
    Cold { active: bool },
    Transitioning,
    Ignore,
}

/// Rule — Require exact selected enabled default, or same-lane live cold row; retain ordinary drain veto.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures writable_shape_row_rule(lane, row_lane, mode, status, replicas, pool_id, selected, result),
))]
pub fn plan_writable_shape_row(
    lane: WarmPoolLane,
    row_lane: WarmPoolLane,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    replicas: u32,
    pool_id: &str,
    selected: Option<&str>,
) -> WritableShapeRow {
    let same_lane = matches!(
        (lane, row_lane),
        (WarmPoolLane::Agent, WarmPoolLane::Agent) | (WarmPoolLane::Machine, WarmPoolLane::Machine)
    );
    if !same_lane {
        return WritableShapeRow::Ignore;
    }
    let active = matches!(status, WarmPoolStatus::Active);
    let live = active || matches!(status, WarmPoolStatus::Preparing);
    match mode {
        WarmPoolMode::LaneDefault
            if live && replicas > 0 && matches!(selected, Some(id) if id == pool_id) =>
        {
            WritableShapeRow::SelectedDefault { active }
        }
        WarmPoolMode::OnDemandCold if live => WritableShapeRow::Cold { active },
        WarmPoolMode::OnDemandCold if !matches!(status, WarmPoolStatus::Retired) => {
            WritableShapeRow::Transitioning
        }
        _ => WritableShapeRow::Ignore,
    }
}

/// Record the occupied namespace before deciding whether a row can serve demand.
/// Rule — occupied pool generation keeps every prior observation
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures occupied_pool_generation_rule(occupied, generation, result),
))]
pub fn observe_occupied_pool_generation(occupied: Option<u64>, generation: u64) -> u64 {
    occupied.unwrap_or(0).max(generation)
}

/// Rank cold rows by active state, generation, then full pool ID byte order.
/// Rule — cold pool order uses active state generation and pool identity
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prefer_cold_pool_rule(candidate, previous, result),
))]
pub fn prefer_cold_pool(candidate: (bool, u64, &str), previous: Option<(bool, u64, &str)>) -> bool {
    let Some(prior) = previous else {
        return true;
    };
    if candidate.0 != prior.0 {
        return candidate.0;
    }
    if candidate.1 != prior.1 {
        return candidate.1 > prior.1;
    }
    text_after(candidate.2, prior.2)
}

/// Durable resolution of a direct Sandbox Create shape.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritablePoolShape {
    /// A non-retired writable target already exists for this exact logical shape.
    Live { pool_id: String, active: bool },
    /// A matching generation is currently Draining or Removing; caller must retry instead of
    /// falling back to a retired native pool definition.
    Transitioning,
    /// No live or transitioning target exists; `next_generation > 0` indicates earlier
    /// generations retired and must never be recreated in Kubernetes.
    Absent { next_generation: u64 },
}

/// A live cold row wins before the ordinary transition veto and new generation.
/// Rule — writable pool resolution keeps cold before transition and saturates generation
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures finish_writable_pool_rule(cold, transitioning, occupied, result),
))]
pub fn finish_writable_pool(
    cold: Option<(bool, u64, String)>,
    transitioning: bool,
    occupied: Option<u64>,
) -> WritablePoolShape {
    if let Some((active, _, pool_id)) = cold {
        return WritablePoolShape::Live { pool_id, active };
    }
    if transitioning {
        return WritablePoolShape::Transitioning;
    }
    let next_generation = match occupied {
        None => 0,
        Some(generation) => generation.checked_add(1).unwrap_or(u64::MAX),
    };
    WritablePoolShape::Absent { next_generation }
}
