use cma_usage::{
    sandbox_metrics::Range,
    sandbox_usage_evidence::measured_rules::{measured_bindings_disjoint, MeasuredBindingClaim},
};
use vstd::prelude::*;

verus! {

pub fn check_measured_claims() {
    let minute = Range { from: 0, to: 60 };
    let own = MeasuredBindingClaim { id: "own", sandbox: "scope", physical_key: "device", range: minute };
    let foreign = MeasuredBindingClaim { id: "foreign", sandbox: "foreign", physical_key: "device", range: minute };
    let separated = MeasuredBindingClaim { range: Range { from: 60, to: 80 }, ..foreign };
    let empty = measured_bindings_disjoint(&[], "scope", minute);
    let one = measured_bindings_disjoint(&[own], "scope", minute);
    let distinct = measured_bindings_disjoint(&[own, separated, own], "scope", minute);
    let bad_tail = measured_bindings_disjoint(&[separated, own, foreign], "scope", minute);
    let bad_head = measured_bindings_disjoint(&[foreign, own, separated], "scope", minute);
    let first_own = measured_bindings_disjoint(&[own, foreign, separated], "scope", minute);
    let last_own = measured_bindings_disjoint(&[separated, foreign, own], "scope", minute);
    assert(empty && one && distinct && !bad_tail && !bad_head && !first_own && !last_own); // checks measured_disjoint_rule with measured_claims_client::check_measured_claims in measured_binding_overlap_uses_the_whole_minute_cohort
}

}
