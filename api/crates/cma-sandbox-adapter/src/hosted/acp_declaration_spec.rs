verus! {

pub open spec fn ready_legacy_json_budget_rule(bounded: bool, pools_present: bool, checked: bool) -> bool {
    checked == (bounded && !pools_present)
}

pub open spec fn ready_lane_rule(lanes: Seq<String>, required: &str, found: bool) -> bool {
    found == (exists|index: int| 0 <= index < lanes.len() && (#[trigger] lanes[index]@) == required@)
}

pub open spec fn ready_identity_rule(
    kind: &str, version: u32, actual_agent: &str, expected_agent: &str,
    lanes: Seq<String>, matches: bool,
) -> bool {
    matches == (kind@ == "ready"@ && version == 1 && actual_agent@ == expected_agent@
        && ready_lane_rule(lanes, "ctl", true) && ready_lane_rule(lanes, "conv", true))
}

pub open spec fn ready_owner_protocol_rule(observed: u32, required: u32, matches: bool) -> bool {
    matches == (observed == required)
}

pub open spec fn ready_owners_rule(observed: ReadyOwner<'_>, held: ReadyOwner<'_>, matches: bool) -> bool {
    matches == (observed.epoch == held.epoch && observed.instance_id@ == held.instance_id@
        && observed.agent_id@ == held.agent_id@ && observed.protocol == held.protocol)
}

pub open spec fn ready_ownership_refusal_rule(
    active: bool, declared: bool, exact: bool, output_present: bool,
    refusal: Option<ReadyOwnershipRefusal>,
) -> bool {
    match refusal {
        Some(ReadyOwnershipRefusal::MissingCapabilities) => active && !(declared && exact && output_present),
        Some(ReadyOwnershipRefusal::Unowned) => !active && declared,
        None => (active && declared && exact && output_present) || (!active && !declared),
    }
}

pub open spec fn ready_output_missing_rule(bounded: bool, output_present: bool, refused: bool) -> bool {
    refused == (bounded && !output_present)
}

}
