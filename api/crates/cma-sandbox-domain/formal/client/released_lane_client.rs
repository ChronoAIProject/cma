use cma_sandbox_domain::released_lane::ReleasedLane;
use vstd::prelude::*;

verus! {

pub fn check_captured_lane() {
    let selected = ReleasedLane::Machine.version_in("agent", None);
    assert(selected is None); // checks lane_version with released_lane_client::check_captured_lane in released_lane::captured_release_never_falls_back_between_lanes
}

}
