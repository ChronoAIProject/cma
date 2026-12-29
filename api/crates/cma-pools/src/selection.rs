//! Pure selection and capacity rules for pool snapshots.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

use crate::warm_pool::{
    LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolModelError, WarmPoolStatus, WarmPoolTarget,
    MAX_TARGET_REPLICAS,
};

/// Ready spare capacity takes priority, then the latest generation.
/// On a tie, the first eligible cached pool is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cache_selection(ready, generation, current, r)))]
pub fn prefer_cached_pool(ready: bool, generation: u64, current: Option<(bool, u64)>) -> bool {
    match current {
        None => true,
        Some((has_ready, revision)) => {
            (ready && !has_ready) || (ready == has_ready && generation > revision)
        }
    }
}

/// Prefer the operator's retained target and cap it at the maximum pool size.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures effective_replica_count(default, operator, r)))]
pub fn effective_replicas(default: u32, operator: Option<u32>) -> u32 {
    operator.unwrap_or(default).min(MAX_TARGET_REPLICAS)
}

/// Values published by an operator selection and any distinct candidate to drain afterwards.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OperatorSelection<'a> {
    pub pool_id: &'a str,
    pub image: &'a str,
    pub replicas: u32,
    pub release_seq: u64,
    pub drain_candidate: Option<&'a str>,
}

/// How an operator selection affects the pool that currently holds the lane's slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreviousPoolAction {
    Reuse,
    Disable { replicas: u32 },
    Keep,
}

/// Disable a different pool with nonzero capacity before publishing its replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures previous_pool_action(previous, selected_id, r)))]
pub fn plan_previous_pool(previous: Option<(&str, u32)>, selected_id: &str) -> PreviousPoolAction {
    match previous {
        Some((previous_id, _)) if previous_id == selected_id => PreviousPoolAction::Reuse,
        Some((_, replicas)) if replicas > 0 => PreviousPoolAction::Disable { replicas: 0 },
        _ => PreviousPoolAction::Keep,
    }
}

/// Plan a lane's single selected pool while advancing beyond the staged release.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures operator_selection(lane, id, image, replicas, r)))]
pub fn plan_operator_selection<'a>(
    lane: &'a LaneRelease,
    id: &'a str,
    image: &'a str,
    replicas: u32,
) -> Result<OperatorSelection<'a>, WarmPoolModelError> {
    let release_seq = lane.next_release_seq()?;
    let drain_candidate = match &lane.candidate {
        Some(candidate) if candidate.pool_id.as_str() != id => Some(candidate.pool_id.as_str()),
        _ => None,
    };
    Ok(OperatorSelection {
        pool_id: id,
        image,
        replicas,
        release_seq,
        drain_candidate,
    })
}

/// The identity and resources decoded from a selected pool's configuration or binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SelectedPoolShape<'a> {
    pub id: &'a str,
    pub image: &'a str,
    pub cpu_millis: u32,
    pub memory_mib: u32,
}

/// Accept only the lane's selected default when its record and allocation shape agree.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures selected_pool_matches(lane, id, active_image, target, target_image, &shape, r)))]
pub fn matches_selected_pool(
    lane: WarmPoolLane,
    id: &str,
    active_image: Option<&str>,
    target: &WarmPoolTarget,
    target_image: &str,
    shape: SelectedPoolShape<'_>,
) -> bool {
    shape.id == id
        && target.pool_id.as_str() == id
        && matches!(target.mode, WarmPoolMode::LaneDefault)
        && target.lane().is_machine() == lane.is_machine()
        && matches!(active_image, Some(image) if image == target_image)
        && shape.image == target_image
        && shape.cpu_millis > 0
        && shape.memory_mib > 0
        && matches!(
            target.status,
            WarmPoolStatus::Preparing | WarmPoolStatus::Active
        )
}
