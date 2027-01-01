use cma_sandbox_contract::released_runtime_rules::{
    released_image_allowed, released_snapshot_matches, ReleaseIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_released_image() {
    let agent = released_image_allowed("agent", None, "agent");
    let machine = released_image_allowed("agent", Some("machine"), "machine");
    let absent = released_image_allowed("agent", None, "machine");
    let foreign = released_image_allowed("agent", Some("machine"), "other");
    assert(agent && machine && !absent && !foreign); // checks released_image_allowed_rule with released_runtime_client::check_released_image in released_runtime::release_matches_both_pins_and_refuses_stale_revision
}

pub fn check_released_snapshot() {
    let equal = released_snapshot_matches(
        ReleaseIdentity { revision: 7, agent: "agent", machine: Some("machine"), lanes: Some((2, Some(3))) },
        ReleaseIdentity { revision: 7, agent: "agent", machine: Some("machine"), lanes: Some((2, Some(3))) },
    );
    let different_lane = released_snapshot_matches(
        ReleaseIdentity { revision: 7, agent: "agent", machine: Some("machine"), lanes: Some((2, Some(3))) },
        ReleaseIdentity { revision: 7, agent: "agent", machine: Some("machine"), lanes: Some((2, Some(4))) },
    );
    let absent_machine = released_snapshot_matches(
        ReleaseIdentity { revision: 7, agent: "agent", machine: Some(""), lanes: None },
        ReleaseIdentity { revision: 7, agent: "agent", machine: None, lanes: None },
    );
    assert(equal && !different_lane && !absent_machine); // checks released_snapshot_matches_rule with released_runtime_client::check_released_snapshot in released_runtime::release_matches_both_pins_and_refuses_stale_revision
}

}
