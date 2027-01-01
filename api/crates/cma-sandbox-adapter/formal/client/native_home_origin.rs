use cma_sandbox_adapter::native_home_origin_policy::*;
use vstd::prelude::*;

verus! {

pub fn both_original_claim_names_and_every_coordinate_are_required() {
    proof {
        reveal_strlit("old"); reveal_strlit("scoped"); reveal_strlit("other");
        reveal_strlit("present"); reveal_strlit("");
    }
    let expected = ("old", "scoped", "present", "present", "present");
    let mut data = HomeOriginCoordinates {
        claim_name: "old", resource_version: "present",
        pool_digest: "present", pool_name: "present", template_name: "present",
    };
    let legacy = home_origin_coordinates_match(&data, expected);
    data.claim_name = "scoped";
    let scoped = home_origin_coordinates_match(&data, expected);
    data.claim_name = "other";
    let unrelated = home_origin_coordinates_match(&data, expected);
    data.claim_name = "old";
    data.resource_version = "";
    let no_version = home_origin_coordinates_match(&data, expected);
    data.resource_version = "present";
    data.pool_digest = "other";
    let digest = home_origin_coordinates_match(&data, expected);
    data.pool_digest = "present";
    data.pool_name = "other";
    let pool = home_origin_coordinates_match(&data, expected);
    data.pool_name = "present";
    data.template_name = "other";
    let template = home_origin_coordinates_match(&data, expected);
    assert(legacy && scoped && !unrelated && !no_version && !digest && !pool && !template); // checks home_origin_coordinates_rule with native_home_origin::both_original_claim_names_and_every_coordinate_are_required in native_home_origin::home_origin_authority_requires_every_coordinate
}

pub fn each_original_identity_is_required() {
    let original = home_origin_authority_matches(true, true, true, true, true);
    let request = home_origin_authority_matches(false, true, true, true, true);
    let coordinates = home_origin_authority_matches(true, false, true, true, true);
    let claim = home_origin_authority_matches(true, true, false, true, true);
    let member = home_origin_authority_matches(true, true, true, false, true);
    let pvc = home_origin_authority_matches(true, true, true, true, false);
    assert(original && !request && !coordinates && !claim && !member && !pvc); // checks home_origin_authority_rule with native_home_origin::each_original_identity_is_required in native_home_origin::home_origin_authority_requires_every_coordinate
}

}
