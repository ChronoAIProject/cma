//! Construct and select prepared reservation plans by release lane.

use crate::{released_runtime::ReleasedLane, warm_pool::WarmPoolLane};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_plan_set_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MACHINE_IMAGE_MISSING: &str = "prepared Machine image missing";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedPlans<P> {
    pub agent: Option<P>,
    pub machine: Option<P>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedLaneConfig<'a> {
    pub image: &'a str,
    pub runtime_image: Option<&'a str>,
    pub machine_environment: Option<(&'static str, &'static str)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_lane_config_rule(count, image, lane, result),
))]
pub fn prepared_lane_config(
    count: u8,
    image: &str,
    lane: WarmPoolLane,
) -> Option<PreparedLaneConfig<'_>> {
    if count == 0 {
        return None;
    }
    let (runtime_image, machine_environment) = match lane {
        WarmPoolLane::Agent => (None, None),
        WarmPoolLane::Machine => (Some(image), Some(("CMA_MACHINE_INCLUDED", "1"))),
    };
    Some(PreparedLaneConfig {
        image,
        runtime_image,
        machine_environment,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_machine_config_rule(count, image, result),
))]
pub fn prepared_machine_config(
    count: u8,
    image: Option<&str>,
) -> Result<Option<PreparedLaneConfig<'_>>, &'static str> {
    match image {
        Some(image) => Ok(prepared_lane_config(count, image, WarmPoolLane::Machine)),
        None if count == 0 => Ok(None),
        None => Err(MACHINE_IMAGE_MISSING),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_release_plan_rule(plans, lane, result),
))]
pub fn prepared_release_plan<P>(plans: &PreparedPlans<P>, lane: WarmPoolLane) -> Option<&P> {
    match lane {
        WarmPoolLane::Agent => plans.agent.as_ref(),
        WarmPoolLane::Machine => plans.machine.as_ref(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparedLaneReleaseChanged;

/// Return the actual selected capacity only for the requested release image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_selected_capacity_rule(selected, requested, result)))]
pub fn prepared_selected_capacity<C>(
    selected: Option<(&str, C)>,
    requested: &str,
) -> Result<Option<C>, PreparedLaneReleaseChanged> {
    match selected {
        Some((image, capacity)) if image == requested => Ok(Some(capacity)),
        Some(_) => Err(PreparedLaneReleaseChanged),
        None => Ok(None),
    }
}

/// Bind the requested image to the same lane of the captured release.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_release_match_rule(lane, agent, machine, requested, result)))]
pub fn prepared_release_matches(
    lane: WarmPoolLane,
    agent: &str,
    machine: Option<&str>,
    requested: &str,
) -> Result<ReleasedLane, PreparedLaneReleaseChanged> {
    let (image, released_lane) = match lane {
        WarmPoolLane::Agent => (Some(agent), ReleasedLane::Agent),
        WarmPoolLane::Machine => (machine, ReleasedLane::Machine),
    };
    if image == Some(requested) {
        Ok(released_lane)
    } else {
        Err(PreparedLaneReleaseChanged)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedLaneTargetError {
    Disabled,
    MissingPlan,
}

/// A positive target requires both enabled selected capacity and a plan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_lane_target_rule(target, replicas, has_plan, result)))]
pub fn validate_prepared_lane_target(
    target: i32,
    replicas: Option<u32>,
    has_plan: bool,
) -> Result<(), PreparedLaneTargetError> {
    if target <= 0 {
        return Ok(());
    }
    if matches!(replicas, None | Some(0)) {
        return Err(PreparedLaneTargetError::Disabled);
    }
    if !has_plan {
        return Err(PreparedLaneTargetError::MissingPlan);
    }
    Ok(())
}

// formal: core — Build the checked Agent plan before resolving and building the checked Machine plan. | prepared_plan_set::prepared_machine_config
pub fn build_prepared_plans<P>(
    agent_count: u8,
    agent_image: &str,
    machine_count: u8,
    machine_image: Option<&str>,
    mut build: impl FnMut(PreparedLaneConfig<'_>) -> Result<P, String>,
) -> Result<PreparedPlans<P>, String> {
    let agent = prepared_lane_config(agent_count, agent_image, WarmPoolLane::Agent)
        .map(&mut build)
        .transpose()?;
    let machine = prepared_machine_config(machine_count, machine_image)?
        .map(build)
        .transpose()?;
    Ok(PreparedPlans { agent, machine })
}

impl<P> PreparedPlans<P> {
    // formal: core — Apply the caller's release update only to the checked plan for this lane. | prepared_plan_set::prepared_release_plan
    pub fn for_release<E>(
        &self,
        lane: WarmPoolLane,
        configure: impl FnOnce(&P) -> Result<P, E>,
    ) -> Result<Option<P>, E> {
        prepared_release_plan(self, lane).map(configure).transpose()
    }
}
