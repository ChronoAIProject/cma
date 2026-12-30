use cma_usage::{
    bridge_parent_allows, bridge_resource_scope, bridge_start, usage_export::EvidenceError,
    BridgeBinding, BridgeParent, PreviousBridge,
};
use vstd::prelude::*;

verus! {

fn check_bridge_parent() {
    let parent = BridgeParent {
        sandbox: "sandbox", owner: "owner", home_generation: Some("volume"),
        runtime_generation: Some(1),
    };
    let binding = BridgeBinding {
        sandbox: "sandbox", owner: "owner", volume_uid: "volume",
        runtime_generation: Some(1), compute: true,
    };
    let exact = bridge_parent_allows(parent, binding);
    assert(exact); // checks bridge_parent_rule as export_bridge_parent with check_bridge_parent in measured_usage::measured_bridge_admits_only_the_bound_parent
    let wrong = BridgeBinding { runtime_generation: Some(2), ..binding };
    let compute = bridge_parent_allows(parent, wrong);
    let home = bridge_parent_allows(parent, BridgeBinding { compute: false, ..wrong });
    assert(!compute && home);
}

fn check_bridge_resource_scope(same_home: bool) {
    let accepted = bridge_resource_scope(false, same_home, false);
    assert(accepted == same_home); // checks bridge_resource_scope_rule as export_bridge_resource_scope with check_bridge_resource_scope in measured_usage::measured_bridge_preserves_gap_and_generation
    let matched = bridge_resource_scope(true, true, true);
    let wrong_runtime = bridge_resource_scope(true, true, false);
    assert(matched && !wrong_runtime);
}

fn check_bridge_start(at: u64) {
    let old = PreviousBridge { from: 100, until: 160, owner: "owner", physical: "part", same_resource: true };
    let placed = bridge_start(Some(old), at, "part", "owner");
    assert((at >= 160 && at <= 250 ==> placed == Ok(100)) // checks bridge_start_rule as export_bridge_start with check_bridge_start in measured_usage::measured_bridge_preserves_gap_and_generation
        && (at > 250 ==> placed == Ok(at))
        && (at < 160 ==> placed == Err(EvidenceError::Corrupt)));
    let exact = bridge_start(Some(old), 250, "part", "owner");
    let backward = bridge_start(Some(old), 159, "part", "owner");
    assert(exact == Ok(100) && backward == Err(EvidenceError::Corrupt));
}

}
