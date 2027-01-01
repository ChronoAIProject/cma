use cma_sandbox_adapter::sandbox_census_policy::*;
use vstd::prelude::*;

verus! {

pub fn exact_owner_or_home_bypasses_annotation_validation() {
    let member = census_bypasses_annotation(true, false);
    let volume = census_bypasses_annotation(false, true);
    let both = census_bypasses_annotation(true, true);
    let no_path = census_bypasses_annotation(false, false);
    assert(member && volume && both && !no_path); // checks census_bypasses_annotation_rule with native_sandbox_census::exact_owner_or_home_bypasses_annotation_validation in native_sandbox_census::census_requires_complete_lists_and_exact_attribution
}

pub fn only_a_missing_native_sandbox_owner_blocks_absence() {
    proof {
        reveal_strlit("agents.x-k8s.io/v1beta1");
        reveal_strlit("agents.x-k8s.io/v1beta2");
        reveal_strlit("Sandbox");
        reveal_strlit("Other");
    }
    let missing = census_orphaned_owner("agents.x-k8s.io/v1beta1", "Sandbox", false);
    let present = census_orphaned_owner("agents.x-k8s.io/v1beta1", "Sandbox", true);
    let other_version = census_orphaned_owner("agents.x-k8s.io/v1beta2", "Sandbox", false);
    let other_kind = census_orphaned_owner("agents.x-k8s.io/v1beta1", "Other", false);
    assert(missing && !present && !other_version && !other_kind); // checks census_orphaned_owner_rule with native_sandbox_census::only_a_missing_native_sandbox_owner_blocks_absence in native_sandbox_census::census_requires_complete_lists_and_exact_attribution
}

pub fn a_scoped_origin_attributes_a_malformed_direct_id() {
    let rescued = census_annotation_outcome(Some(false), true);
    let malformed = census_annotation_outcome(Some(false), false);
    let foreign = census_annotation_outcome(Some(true), false);
    let absent = census_annotation_outcome(None, false);
    assert(rescued == Ok(true) && malformed == Err(()) && foreign == Ok(false) && absent == Ok(false)); // checks census_annotation_outcome_rule with native_sandbox_census::a_scoped_origin_attributes_a_malformed_direct_id in native_sandbox_census::census_uses_origin_only_when_direct_evidence_is_insufficient
}


pub fn only_a_valid_and_scoped_direct_id_bypasses_origin() {
    let scoped = census_direct_id_matches(Some(true), true);
    let foreign = census_direct_id_matches(Some(true), false);
    let malformed = census_direct_id_matches(Some(false), true);
    let absent = census_direct_id_matches(None, true);
    assert(scoped && !foreign && !malformed && !absent); // checks census_direct_id_matches_rule with native_sandbox_census::only_a_valid_and_scoped_direct_id_bypasses_origin in native_sandbox_census::census_uses_origin_only_when_direct_evidence_is_insufficient
}

pub fn later_owner_evidence_cannot_be_omitted() {
    let later: &[bool] = &[false, true];
    let foreign: &[bool] = &[false, false];
    proof {
        assert(later@ =~= seq![false, true]);
        assert(foreign@ =~= seq![false, false]);
    }
    let found = census_any_reference(later);
    let missing = census_any_reference(foreign);
    assert(found && !missing); // checks census_any_reference_rule with native_sandbox_census::later_owner_evidence_cannot_be_omitted in native_sandbox_census::census_requires_complete_lists_and_exact_attribution
}

}
