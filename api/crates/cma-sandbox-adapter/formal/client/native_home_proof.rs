use cma_sandbox_adapter::native_proof_policy::*;
use vstd::prelude::*;

verus! {

pub fn claim_replacement_needs_both_original_fields() {
    proof { reveal_strlit("claim"); reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = native_home_claim_matches("claim", "claim", Some("uid"), "uid");
    let name = native_home_claim_matches("claim", "other", Some("uid"), "uid");
    let replacement = native_home_claim_matches("claim", "claim", Some("other"), "uid");
    let missing = native_home_claim_matches("claim", "claim", None, "uid");
    assert(exact && !name && !replacement && !missing); // checks native_home_claim_matches_rule with native_home_proof::claim_replacement_needs_both_original_fields in native_home_proof::native_home_claim_requires_matching_name_and_uid
}

pub fn resource_revision_requires_present_live_identity() {
    proof { reveal_strlit(""); reveal_strlit("uid"); reveal_strlit("7"); }
    let exact = native_home_resource_revision(false, Some("uid"), Some("7"));
    let deleting = native_home_resource_revision(true, Some("uid"), Some("7"));
    let no_uid = native_home_resource_revision(false, None, Some("7"));
    let empty_uid = native_home_resource_revision(false, Some(""), Some("7"));
    let no_version = native_home_resource_revision(false, Some("uid"), None);
    let empty_version = native_home_resource_revision(false, Some("uid"), Some(""));
    assert(exact == Some(("uid", "7")) && deleting.is_none() && no_uid.is_none() && empty_uid.is_none() && no_version.is_none() && empty_version.is_none()); // checks native_home_resource_revision_rule with native_home_proof::resource_revision_requires_present_live_identity in native_home_proof::only_the_exact_three_live_revisions_can_reuse_home_authority
}

pub fn no_field_of_the_prior_revision_can_change() {
    proof {
        reveal_strlit("claim"); reveal_strlit("member"); reveal_strlit("volume");
        reveal_strlit("7"); reveal_strlit("8"); reveal_strlit("other");
    }
    let exact = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let changed_claim = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("other", "7"), member: ("member", "7"), volume: ("volume", "7") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let changed_claim_version = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("claim", "8"), member: ("member", "7"), volume: ("volume", "7") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let changed_member = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("other", "7"), volume: ("volume", "7") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let changed_member_version = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "8"), volume: ("volume", "7") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let changed_volume = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("other", "7") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let changed_volume_version = native_home_revision_reusable(
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "8") }),
        Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }),
    );
    let no_current = native_home_revision_reusable(None, Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }));
    let no_prior = native_home_revision_reusable(Some(NativeRevisionView { claim: ("claim", "7"), member: ("member", "7"), volume: ("volume", "7") }), None);
    assert(exact && !changed_claim && !changed_claim_version && !changed_member && !changed_member_version && !changed_volume && !changed_volume_version && !no_current && !no_prior); // checks native_home_revision_reusable_rule with native_home_proof::no_field_of_the_prior_revision_can_change in native_home_proof::only_the_exact_three_live_revisions_can_reuse_home_authority
}

}
