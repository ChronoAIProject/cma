use cma_sandbox_adapter::hosted_acp_declaration::*;
use vstd::prelude::*;

verus! {

pub fn check_ready_legacy_json_budget() {
    let legacy = ready_uses_legacy_json_budget(true, false);
    let admitted = ready_uses_legacy_json_budget(true, true);
    let disabled = ready_uses_legacy_json_budget(false, false);
    assert(legacy && !admitted && !disabled); // checks ready_legacy_json_budget_rule with hosted_acp_declaration::check_ready_legacy_json_budget in hosted_acp_declaration::ready_json_budget_selects_only_unadmitted_bounded_output
}

pub fn check_ready_lanes(lanes: &[String]) {
    let actual = ready_identity_matches("ready", 1, "agent", "agent", lanes);
    let ghost ctl = exists|i: int| 0 <= i < lanes@.len() && (#[trigger] lanes@[i]@) == "ctl"@;
    let ghost conv = exists|i: int| 0 <= i < lanes@.len() && (#[trigger] lanes@[i]@) == "conv"@;
    assert(actual == (ctl && conv)); // checks ready_lane_rule with hosted_acp_declaration::check_ready_lanes in hosted_acp_declaration::ready_declaration_requires_both_exact_lanes
}

pub fn check_ready_identity(kind: &str, agent: &str, expected: &str, lanes: &[String]) {
    let actual = ready_identity_matches(kind, 1, agent, expected, lanes);
    let newer = ready_identity_matches("ready", 2, expected, expected, lanes);
    let zero = ready_identity_matches("ready", 0, expected, expected, lanes);
    let ghost ctl = exists|i: int| 0 <= i < lanes@.len() && (#[trigger] lanes@[i]@) == "ctl"@;
    let ghost conv = exists|i: int| 0 <= i < lanes@.len() && (#[trigger] lanes@[i]@) == "conv"@;
    assert(!newer && !zero // checks ready_identity_rule with hosted_acp_declaration::check_ready_identity in hosted_acp_declaration::ready_declaration_requires_exact_kind_version_and_agent
        && actual == (kind@ == "ready"@ && agent@ == expected@ && ctl && conv));
}

pub fn check_ready_owner_protocol(observed: u32, expected: u32) {
    let actual = ready_owner_protocol_matches(observed, expected);
    let exact = ready_owner_protocol_matches(1, 1);
    let higher = ready_owner_protocol_matches(2, 1);
    assert(actual == (observed == expected) && exact && !higher); // checks ready_owner_protocol_rule with hosted_acp_declaration::check_ready_owner_protocol in hosted_acp_declaration::ready_ownership_checks_the_protocol_and_every_owner_field
}

pub fn check_ready_owner_identity(observed: ReadyOwner<'_>, held: ReadyOwner<'_>) {
    let ghost expected = observed.protocol == held.protocol && observed.agent_id@ == held.agent_id@
        && observed.instance_id@ == held.instance_id@ && observed.epoch == held.epoch;
    let actual = ready_owners_match(observed, held);
    let wrong_epoch = ready_owners_match(
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "manager", epoch: 3 },
        ReadyOwner { protocol: 1, agent_id: "agent", instance_id: "manager", epoch: 4 },
    );
    assert(actual == expected && !wrong_epoch); // checks ready_owners_rule with hosted_acp_declaration::check_ready_owner_identity in hosted_acp_declaration::ready_ownership_checks_the_protocol_and_every_owner_field
}

pub fn check_ready_ownership() {
    let owned = ready_ownership_refusal(true, true, true, true);
    let unowned = ready_ownership_refusal(false, true, false, true);
    let legacy = ready_ownership_refusal(false, false, false, false);
    let output_missing = ready_ownership_refusal(true, true, true, false);
    let no_owner = ready_ownership_refusal(true, false, false, true);
    let wrong_owner = ready_ownership_refusal(true, true, false, true);
    assert(owned.is_none() && legacy.is_none() && unowned == Some(ReadyOwnershipRefusal::Unowned) // checks ready_ownership_refusal_rule with hosted_acp_declaration::check_ready_ownership in hosted_acp_declaration::ready_ownership_preserves_both_distinct_refusals
        && output_missing == Some(ReadyOwnershipRefusal::MissingCapabilities)
        && no_owner == Some(ReadyOwnershipRefusal::MissingCapabilities)
        && wrong_owner == Some(ReadyOwnershipRefusal::MissingCapabilities));
}

pub fn check_ready_output() {
    let legacy = ready_output_missing(false, false);
    let retained = ready_output_missing(true, true);
    let missing = ready_output_missing(true, false);
    assert(!legacy && !retained && missing); // checks ready_output_missing_rule with hosted_acp_declaration::check_ready_output in hosted_acp_declaration::ready_json_budget_selects_only_unadmitted_bounded_output
}

}
