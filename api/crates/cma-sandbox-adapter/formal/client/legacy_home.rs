use cma_sandbox_adapter::legacy_home_policy::*;
use vstd::prelude::*;

verus! {

pub fn the_original_member_needs_exactly_one_matching_claim_owner() {
    proof {
        reveal_strlit("member"); reveal_strlit("namespace"); reveal_strlit("uid");
        reveal_strlit("1"); reveal_strlit(""); reveal_strlit("api");
        reveal_strlit("SandboxClaim"); reveal_strlit("claim"); reveal_strlit("other");
    }
    let owner = ("api", "SandboxClaim", "claim", "uid", Some(true));
    let different = ("api", "SandboxClaim", "claim", "other", Some(true));
    let matching: &[(&str, &str, &str, &str, Option<bool>)] = &[owner];
    let foreign: &[(&str, &str, &str, &str, Option<bool>)] = &[different];
    let both: &[(&str, &str, &str, &str, Option<bool>)] = &[owner, different];
    let expected = ("member", "namespace");
    let authority = ("api", "claim", "uid");
    let mut member = LegacyHomeMember {
        name: "member", namespace: Some("namespace"), uid: Some("uid"),
        version: Some("1"), deleting: false, owners: matching,
    };
    let exact = legacy_home_member_matches(&member, expected, authority);
    member.owners = foreign;
    let wrong = legacy_home_member_matches(&member, expected, authority);
    member.owners = both;
    let extra = legacy_home_member_matches(&member, expected, authority);
    member.owners = matching;
    member.version = Some("");
    let stale = legacy_home_member_matches(&member, expected, authority);
    assert(exact && !wrong && !extra && !stale); // checks legacy_home_member_rule with legacy_home::the_original_member_needs_exactly_one_matching_claim_owner in legacy_home::legacy_member_requires_one_exact_live_controller
}

pub fn legacy_pvc_keeps_the_original_seed_and_pool() {
    proof { reveal_strlit("seed"); reveal_strlit("pool"); reveal_strlit("other"); }
    let expected = ("seed", "pool");
    let original = legacy_home_pvc_lineage_matches((Some("seed"), Some("pool")), expected);
    let seed = legacy_home_pvc_lineage_matches((Some("other"), Some("pool")), expected);
    let pool = legacy_home_pvc_lineage_matches((Some("seed"), Some("other")), expected);
    let missing = legacy_home_pvc_lineage_matches((Some("seed"), None), expected);
    assert(original && !seed && !pool && !missing); // checks legacy_home_pvc_lineage_rule with legacy_home::legacy_pvc_keeps_the_original_seed_and_pool in legacy_home::legacy_volume_requires_unpublished_original_authority
}

pub fn owned_pvc_requires_original_owner_and_no_adoption_markers() {
    let original = legacy_home_owned_pvc_allowed(true, false, false);
    let wrong_owner = legacy_home_owned_pvc_allowed(false, false, false);
    let adopted = legacy_home_owned_pvc_allowed(true, true, false);
    let managed = legacy_home_owned_pvc_allowed(true, false, true);
    assert(original && !wrong_owner && !adopted && !managed); // checks legacy_home_owned_pvc_rule with legacy_home::owned_pvc_requires_original_owner_and_no_adoption_markers in legacy_home::legacy_volume_requires_unpublished_original_authority
}

pub fn legacy_template_edits_keep_initializer_and_probe_independent() {
    let init = legacy_home_template_edits((true, true), (true, true));
    let probe = legacy_home_template_edits((false, true), (false, true));
    let neither = legacy_home_template_edits((true, false), (false, false));
    assert(init == (true, false) && probe == (false, true) && neither == (false, false)); // checks legacy_home_template_edits_rule with legacy_home::legacy_template_edits_keep_initializer_and_probe_independent in legacy_home::legacy_member_template_preserves_the_canonical_probe
}

pub fn check_legacy_home_publication_retained() {
    let accepted = legacy_home_publication_retained(true, Some(true));
    let wrong_first = legacy_home_publication_retained(false, Some(true));
    let wrong_second = legacy_home_publication_retained(true, Some(false));
    let wrong_last = legacy_home_publication_retained(true, None);
    assert(accepted && !wrong_first && !wrong_second && !wrong_last); // checks legacy_home_publication_retained_rule with legacy_home::check_legacy_home_publication_retained in legacy_home::legacy_home_publication_retained_boundaries
}

pub fn check_legacy_home_reuse_volume() {
    let accepted = legacy_home_reuse_volume(true, 0);
    let wrong_first = legacy_home_reuse_volume(false, 0);
    let wrong_second = legacy_home_reuse_volume(true, 1);
    let wrong_last = legacy_home_reuse_volume(true, 2);
    assert(accepted && !wrong_first && !wrong_second && !wrong_last); // checks legacy_home_reuse_volume_rule with legacy_home::check_legacy_home_reuse_volume in legacy_home::legacy_home_reuse_volume_boundaries
}

pub fn check_legacy_home_member_ready() {
    let accepted = legacy_home_member_ready(true, Some(true));
    let wrong_first = legacy_home_member_ready(false, Some(true));
    let wrong_second = legacy_home_member_ready(true, Some(false));
    let wrong_last = legacy_home_member_ready(true, None);
    assert(accepted && !wrong_first && !wrong_second && !wrong_last); // checks legacy_home_member_ready_rule with legacy_home::check_legacy_home_member_ready in legacy_home::legacy_home_member_ready_boundaries
}

pub fn check_legacy_home_drift_allowed() {
    let accepted = legacy_home_drift_allowed(true, Some(true), Some(true));
    let wrong_first = legacy_home_drift_allowed(false, Some(true), Some(true));
    let wrong_second = legacy_home_drift_allowed(true, Some(false), Some(true));
    let wrong_last = legacy_home_drift_allowed(true, Some(true), Some(false));
    assert(accepted && !wrong_first && !wrong_second && !wrong_last); // checks legacy_home_drift_allowed_rule with legacy_home::check_legacy_home_drift_allowed in legacy_home::legacy_home_drift_allowed_boundaries
}

pub fn check_legacy_home_conversion_matches() {
    let accepted = legacy_home_conversion_matches(true, Some(true), Some(true));
    let wrong_first = legacy_home_conversion_matches(false, Some(true), Some(true));
    let wrong_second = legacy_home_conversion_matches(true, Some(false), Some(true));
    let wrong_last = legacy_home_conversion_matches(true, Some(true), Some(false));
    assert(accepted && !wrong_first && !wrong_second && !wrong_last); // checks legacy_home_conversion_matches_rule with legacy_home::check_legacy_home_conversion_matches in legacy_home::legacy_home_conversion_matches_boundaries
}

}
