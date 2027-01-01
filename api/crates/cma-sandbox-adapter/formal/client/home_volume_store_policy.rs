use cma_sandbox_adapter::{
    home_export_job_shape::HomeClaimMode,
    home_volume_store_policy::*,
};
use vstd::prelude::*;

verus! {

pub fn check_home_scope(mode: HomeClaimMode, recorded: Option<&str>, configured: &str) {
    let decision = home_scope_decision(mode, recorded, configured);
    assert(if mode is NativeVctEmpty || mode is NativeVctFullHome { decision is Native } // checks home_scope_rule with check_home_scope in home_volume_store::direct_scope_requires_legacy_authority
        else if recorded is Some && recorded->Some_0@ != configured@ { decision is Foreign }
        else { decision is Direct });
    proof { reveal_strlit("scope"); reveal_strlit("foreign"); }
    let historic = home_scope_decision(HomeClaimMode::LegacySnapshot, None, "scope");
    let foreign = home_scope_decision(HomeClaimMode::LegacySnapshot, Some("foreign"), "scope");
    let native = home_scope_decision(HomeClaimMode::NativeVctFullHome, Some("foreign"), "scope");
    assert(historic is Direct && foreign is Foreign && native is Native);
}

pub fn check_home_template(
    expected: &str, uid: Option<&str>, deleting: bool, annotation: Option<&str>, ready: Option<bool>,
) {
    proof { reveal_strlit("1"); reveal_strlit("uid"); reveal_strlit("foreign"); }
    let qualified = home_template_qualified(expected, uid, deleting, annotation, ready);
    assert(qualified == (match (uid, annotation, ready) { // checks home_template_rule with check_home_template in home_volume_store::template_requires_every_observed_field
        (Some(actual), Some(seed), Some(true)) => actual@ == expected@ && seed@ == "1"@ && !deleting,
        _ => false,
    }));
    let exact = home_template_qualified("uid", Some("uid"), false, Some("1"), Some(true));
    let damaged = home_template_qualified("uid", Some("foreign"), false, Some("1"), Some(true));
    assert(exact && !damaged);
}

pub fn check_home_allocation(ordinary: Option<u64>, adopted: Option<u64>) {
    let selected = home_allocation_observation(ordinary, adopted);
    assert(match (ordinary, adopted, selected) { // checks home_allocation_observation_rule with check_home_allocation in home_volume_store::ordinary_and_adopted_conflict_without_selection
        (None, None, HomeAllocationObservation::Absent) => true,
        (Some(_), Some(_), HomeAllocationObservation::Conflicting) => true,
        (Some(left), None, HomeAllocationObservation::Present(value)) => left == value,
        (None, Some(right), HomeAllocationObservation::Present(value)) => right == value,
        _ => false,
    });
    let only_adopted = home_allocation_observation(None, Some(2u64));
    let both = home_allocation_observation(Some(1u64), Some(2u64));
    assert(match only_adopted {
        HomeAllocationObservation::Present(row) => row == 2,
        _ => false,
    });
    assert(both is Conflicting);
}


pub fn check_home_release(version: Option<&str>, deleting: bool) {
    let release = home_claim_release(version, deleting);
    assert(match (version, release) { // checks home_claim_release_rule with check_home_release in home_volume_store::release_requires_the_observed_version_even_before_reread
        (None, HomeClaimRelease::MissingVersion) => true,
        (Some(observed), HomeClaimRelease::MissingVersion) => observed@.len() == 0,
        (Some(observed), HomeClaimRelease::Observe) => observed@.len() > 0 && deleting,
        (Some(observed), HomeClaimRelease::Delete { version }) =>
            observed@.len() > 0 && !deleting && version@ == observed@,
        _ => false,
    });
    proof { reveal_strlit("81"); reveal_strlit(""); }
    let no_version = home_claim_release(None, false);
    let empty_version = home_claim_release(Some(""), true);
    let observing = home_claim_release(Some("81"), true);
    let deleting = home_claim_release(Some("81"), false);
    assert(no_version is MissingVersion && empty_version is MissingVersion && observing is Observe);
    assert(match deleting {
        HomeClaimRelease::Delete { version } => version@ == "81"@,
        _ => false,
    });
}

pub fn check_home_provider_status(status: Option<u16>) {
    let rejected = home_provider_rejection_status(status);
    assert(rejected == match status { // checks home_provider_status_rule with home_volume_store_policy::check_home_provider_status in home_volume_store::provider_status_preserves_rejection_codes
        Some(400) => Some(400),
        Some(401) => Some(401),
        Some(403) => Some(403),
        Some(422) => Some(422),
        _ => None,
    });
}

}
