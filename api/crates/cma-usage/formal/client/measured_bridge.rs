use cma_usage::{
    bridge_parent_allows, bridge_resource_matches, bridge_start, BridgeBinding, BridgeParent,
    BridgeProof, BridgeResource,
};
use vstd::prelude::*;

verus! {

pub fn check_bridge_parent() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let generation = "volume".to_owned();
    let parent = BridgeParent {
        sandbox: "sandbox", owner: "owner",
        resource: BridgeResource { runtime_id: None, runtime_generation: Some(4), home_id: None, home_generation: Some(&generation) },
    };
    let valid = BridgeBinding { sandbox: "sandbox", owner: "owner", volume_uid: "volume", runtime_generation: Some(4), compute: true };
    let foreign = BridgeBinding { sandbox: "sandbox", owner: "other", volume_uid: "volume", runtime_generation: Some(4), compute: true };
    let allowed = bridge_parent_allows(&parent, &valid);
    assert(allowed);
    let denied = bridge_parent_allows(&parent, &foreign);
    assert(!denied); // checks bridge_parent_rule as export_bridge_parent with check_bridge_parent in measured_bridge_admits_only_the_bound_parent
}

pub fn check_bridge_resource() {
    let first = BridgeResource { runtime_id: None, runtime_generation: Some(4), home_id: None, home_generation: None };
    let next = BridgeResource { runtime_id: None, runtime_generation: Some(5), home_id: None, home_generation: None };
    let home = bridge_resource_matches(false, &first, &next);
    assert(home);
    let compute = bridge_resource_matches(true, &first, &next);
    assert(!compute); // checks bridge_resource_rule as export_bridge_resource_scope with check_bridge_resource in measured_bridge_preserves_gap_and_generation
}

pub fn check_bridge_start() {
    let first = BridgeResource { runtime_id: None, runtime_generation: Some(4), home_id: None, home_generation: None };
    let next = BridgeResource { runtime_id: None, runtime_generation: Some(5), home_id: None, home_generation: None };
    let old = BridgeProof { owner: "owner", physical: "binding", resource: first, from: 100, until: 160 };
    let exact_gap = bridge_start(Some(&old), &next, "owner", "binding", false, 250);
    assert(exact_gap == Some(100)); // checks bridge_start_rule as export_bridge_start with check_bridge_start in measured_bridge_preserves_gap_and_generation
    let distant = bridge_start(Some(&old), &next, "owner", "binding", false, 251);
    assert(distant == Some(251));
    let backwards = bridge_start(Some(&old), &next, "owner", "binding", false, 159);
    assert(backwards.is_none());
}

}
