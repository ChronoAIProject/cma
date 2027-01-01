//! The ordered native lane bootstrap inputs.

use crate::{lane_default::first_image, warm_pool::WarmPoolLane};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lane_bootstrap_policy_spec.rs");

/// Rule — Bootstrap Agent before Machine and retain only each lane's own nonblank image.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_bootstrap_plan_rule(agent_image, machine_image, result),
))]
pub fn plan_lane_bootstrap<'a>(
    agent_image: Option<&'a str>,
    machine_image: Option<&'a str>,
) -> [(WarmPoolLane, Option<&'a str>); 2] {
    [
        (WarmPoolLane::Agent, first_image(agent_image)),
        (WarmPoolLane::Machine, first_image(machine_image)),
    ]
}
