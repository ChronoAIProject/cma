//! Validate the runtime identity before admitting a conversation attachment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_declaration_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReadyOwner<'a> {
    pub protocol: u32,
    pub agent_id: &'a str,
    pub instance_id: &'a str,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReadyOwnershipRefusal {
    MissingCapabilities,
    Unowned,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_legacy_json_budget_rule(bounded, pools_present, result)))]
pub fn ready_uses_legacy_json_budget(bounded: bool, pools_present: bool) -> bool {
    bounded && !pools_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures ready_lane_rule(lanes@, required, found)))]
fn has_ready_lane(lanes: &[String], required: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= lanes@.len(),
            forall|prior: int| 0 <= prior < index ==> (#[trigger] lanes@[prior]@) != required@,
        decreases lanes@.len() - index,
    ))]
    while index < lanes.len() {
        if lanes[index].as_str() == required {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(lanes@[index as int]@ == required@);
                assert(exists|prior: int| 0 <= prior < lanes@.len() && (#[trigger] lanes@[prior]@) == required@);
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_identity_rule(kind, version, actual_agent, expected_agent, lanes@, result)))]
pub fn ready_identity_matches(
    kind: &str,
    version: u32,
    actual_agent: &str,
    expected_agent: &str,
    lanes: &[String],
) -> bool {
    kind == "ready"
        && version == 1
        && actual_agent == expected_agent
        && has_ready_lane(lanes, "ctl")
        && has_ready_lane(lanes, "conv")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_owner_protocol_rule(observed, required, result)))]
pub fn ready_owner_protocol_matches(observed: u32, required: u32) -> bool {
    observed == required
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_owners_rule(observed, held, result)))]
pub fn ready_owners_match(observed: ReadyOwner<'_>, held: ReadyOwner<'_>) -> bool {
    observed.protocol == held.protocol
        && observed.agent_id == held.agent_id
        && observed.instance_id == held.instance_id
        && observed.epoch == held.epoch
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_ownership_refusal_rule(active, declared, exact, output_present, result)))]
pub fn ready_ownership_refusal(
    active: bool,
    declared: bool,
    exact: bool,
    output_present: bool,
) -> Option<ReadyOwnershipRefusal> {
    if active {
        if !declared || !exact || !output_present {
            return Some(ReadyOwnershipRefusal::MissingCapabilities);
        }
    } else if declared {
        return Some(ReadyOwnershipRefusal::Unowned);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_output_missing_rule(bounded, output_present, result)))]
pub fn ready_output_missing(bounded: bool, output_present: bool) -> bool {
    bounded && !output_present
}
