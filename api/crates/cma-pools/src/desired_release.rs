//! Select the deployed defaults and image from one released-runtime snapshot.

use crate::warm_pool::WarmPoolLane;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("desired_release_spec.rs");

/// Exact result before any capacity lookup or provider planning.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DesiredReleasePlan<'a, Defaults> {
    Unconfigured,
    EmptyImage,
    Present { image: String, defaults: &'a Defaults },
}

/// Select the original lane's release and defaults, rejecting a configured empty image.
#[cfg_attr(verus_keep_ghost, verus_spec(r =>
    ensures desired_release_rule(lane, agent_image, machine_image, agent_defaults, machine_defaults, r),
))]
pub fn desired_release_plan<'a, Defaults>(
    lane: WarmPoolLane,
    agent_image: String,
    machine_image: Option<String>,
    agent_defaults: &'a Defaults,
    machine_defaults: Option<&'a Defaults>,
) -> DesiredReleasePlan<'a, Defaults> {
    let (image, defaults) = match lane {
        WarmPoolLane::Agent => (Some(agent_image), Some(agent_defaults)),
        WarmPoolLane::Machine => (machine_image, machine_defaults),
    };
    let (Some(image), Some(defaults)) = (image, defaults) else {
        return DesiredReleasePlan::Unconfigured;
    };
    if image.is_empty() {
        DesiredReleasePlan::EmptyImage
    } else {
        DesiredReleasePlan::Present { image, defaults }
    }
}

/// Inventory capacity takes precedence over the deployment's original default.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures inventory_capacity_rule(selected, default, r)))]
pub fn inventory_capacity<Capacity: Copy>(selected: Option<Capacity>, default: Capacity) -> Capacity {
    selected.unwrap_or(default)
}
