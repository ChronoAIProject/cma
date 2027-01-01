use cma_sandbox_adapter::cleanup_pod_metadata_policy::*;
use vstd::prelude::*;

verus! {

pub fn bound_member_requires_the_assigned_name_and_recorded_home() {
    proof { reveal_strlit("name"); reveal_strlit("other"); }
    let bound = cleanup_bound_member(Some("name"), "name", true);
    let absent = cleanup_bound_member(None, "name", true);
    let unrelated = cleanup_bound_member(Some("other"), "name", true);
    let no_home = cleanup_bound_member(Some("name"), "name", false);
    assert(bound && !absent && !unrelated && !no_home); // checks cleanup_bound_member_rule with native_cleanup_pod_metadata::bound_member_requires_the_assigned_name_and_recorded_home in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn later_bound_member_is_observed() {
    proof { reveal_strlit("assigned"); reveal_strlit("other"); }
    let members: &[(&str, bool)] = &[("assigned", false), ("assigned", true)];
    proof { assert(members@ =~= seq![("assigned", false), ("assigned", true)]); }
    let bound = cleanup_has_bound_member(Some("assigned"), members);
    let wrong_name = cleanup_has_bound_member(Some("other"), members);
    assert(bound && !wrong_name); // checks cleanup_bound_members_rule with native_cleanup_pod_metadata::later_bound_member_is_observed in native_cleanup_pod_metadata::orphan_requires_cold_or_exact_warm_pool_evidence
}

pub fn observed_pod_needs_its_namespace_name_and_uid() {
    proof { reveal_strlit("namespace"); reveal_strlit("other"); reveal_strlit("uid"); reveal_strlit("name"); reveal_strlit(""); }
    let complete = cleanup_pod_metadata_matches(Some("namespace"), "namespace", Some("uid"), "name");
    let foreign = cleanup_pod_metadata_matches(Some("other"), "namespace", Some("uid"), "name");
    let missing_namespace = cleanup_pod_metadata_matches(None, "namespace", Some("uid"), "name");
    let missing_uid = cleanup_pod_metadata_matches(Some("namespace"), "namespace", None, "name");
    let empty_uid = cleanup_pod_metadata_matches(Some("namespace"), "namespace", Some(""), "name");
    let empty_name = cleanup_pod_metadata_matches(Some("namespace"), "namespace", Some("uid"), "");
    assert(complete && !foreign && !missing_namespace && !missing_uid && !empty_uid && !empty_name); // checks cleanup_pod_metadata_rule with native_cleanup_pod_metadata::observed_pod_needs_its_namespace_name_and_uid in native_cleanup_pod_metadata::pod_watch_requires_the_complete_initial_bookmark
}

pub fn a_terminal_bookmark_requires_the_actual_marker_and_nonzero_version() {
    proof { reveal_strlit("true"); reveal_strlit("false"); reveal_strlit("7"); reveal_strlit("0"); reveal_strlit(""); }
    let complete = cleanup_initial_bookmark(Some("true"), "7");
    let absent = cleanup_initial_bookmark(None, "7");
    let false_marker = cleanup_initial_bookmark(Some("false"), "7");
    let zero = cleanup_initial_bookmark(Some("true"), "0");
    let empty = cleanup_initial_bookmark(Some("true"), "");
    assert(complete && !absent && !false_marker && !zero && !empty); // checks cleanup_initial_bookmark_rule with native_cleanup_pod_metadata::a_terminal_bookmark_requires_the_actual_marker_and_nonzero_version in native_cleanup_pod_metadata::pod_watch_requires_the_complete_initial_bookmark
}

pub fn orphan_requires_one_exact_owner_and_affirmative_provenance() {
    proof { reveal_strlit("pod"); reveal_strlit("other"); }
    let cold = cleanup_foreign_orphan(1, Some(true), "pod", "pod", true, false);
    let pool = cleanup_foreign_orphan(1, Some(true), "pod", "pod", false, true);
    let unconfirmed = cleanup_foreign_orphan(1, None, "pod", "pod", true, true);
    let additional_owner = cleanup_foreign_orphan(2, Some(true), "pod", "pod", true, true);
    let wrong_name = cleanup_foreign_orphan(1, Some(true), "pod", "other", true, true);
    let no_provenance = cleanup_foreign_orphan(1, Some(true), "pod", "pod", false, false);
    assert(cold && pool && !unconfirmed && !additional_owner && !wrong_name && !no_provenance); // checks cleanup_foreign_orphan_rule with native_cleanup_pod_metadata::orphan_requires_one_exact_owner_and_affirmative_provenance in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn live_parent_matches_exact_namespace_name_and_uid() {
    proof { reveal_strlit("namespace"); reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); }
    let same = cleanup_parent_matches(Some("namespace"), "namespace", "name", Some("uid"), "name", "uid");
    let other_scope = cleanup_parent_matches(Some("other"), "namespace", "name", Some("uid"), "name", "uid");
    let other_name = cleanup_parent_matches(Some("namespace"), "namespace", "other", Some("uid"), "name", "uid");
    let other_uid = cleanup_parent_matches(Some("namespace"), "namespace", "name", Some("other"), "name", "uid");
    let absent_uid = cleanup_parent_matches(Some("namespace"), "namespace", "name", None, "name", "uid");
    assert(same && !other_scope && !other_name && !other_uid && !absent_uid); // checks cleanup_parent_matches_rule with native_cleanup_pod_metadata::live_parent_matches_exact_namespace_name_and_uid in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn foreign_claim_cannot_reuse_either_retained_identity() {
    proof { reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); }
    let foreign = cleanup_foreign_claim("other", "other", "name", "uid");
    let same_name = cleanup_foreign_claim("name", "other", "name", "uid");
    let same_uid = cleanup_foreign_claim("other", "uid", "name", "uid");
    assert(foreign && !same_name && !same_uid); // checks cleanup_foreign_claim_rule with native_cleanup_pod_metadata::foreign_claim_cannot_reuse_either_retained_identity in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn provenance_digest_requires_every_byte_and_exact_width() {
    let qualified = cleanup_hex(&[b'0', b'f'], 2);
    let wrong_width = cleanup_hex(&[b'0', b'f'], 1);
    let uppercase = cleanup_hex(&[b'0', b'F'], 2);
    assert(qualified && !wrong_width && !uppercase); // checks cleanup_hex_rule with native_cleanup_pod_metadata::provenance_digest_requires_every_byte_and_exact_width in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn pod_claim_matches_exact_uid_or_claim_kind_and_name() {
    proof { reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); reveal_strlit("SandboxClaim"); }
    let uid = cleanup_pod_claim_match("uid", "other", "other", "uid", "name");
    let claimed = cleanup_pod_claim_match("other", "SandboxClaim", "name", "uid", "name");
    let wrong_kind = cleanup_pod_claim_match("other", "other", "name", "uid", "name");
    let wrong_name = cleanup_pod_claim_match("other", "SandboxClaim", "other", "uid", "name");
    assert(uid && claimed && !wrong_kind && !wrong_name); // checks cleanup_pod_claim_match_rule with native_cleanup_pod_metadata::pod_claim_matches_exact_uid_or_claim_kind_and_name in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn a_candidate_parent_has_both_native_kind_and_api_prefix() {
    proof { reveal_strlit("Sandbox"); reveal_strlit("other"); }
    let native = cleanup_read_pod_parent("Sandbox", b"agents.x-k8s.io/");
    let wrong_kind = cleanup_read_pod_parent("other", b"agents.x-k8s.io/");
    let wrong_api = cleanup_read_pod_parent("Sandbox", b"agents.x-k8s.io");
    assert(native && !wrong_kind && !wrong_api); // checks cleanup_read_pod_parent_rule with native_cleanup_pod_metadata::a_candidate_parent_has_both_native_kind_and_api_prefix in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn only_attributed_pool_pods_need_a_parent_reference() {
    let uncertain = cleanup_requires_pod_parent(false, true);
    let has_parent = cleanup_requires_pod_parent(true, true);
    let not_attributed = cleanup_requires_pod_parent(false, false);
    assert(uncertain && !has_parent && !not_attributed); // checks cleanup_requires_pod_parent_rule with native_cleanup_pod_metadata::only_attributed_pool_pods_need_a_parent_reference in native_cleanup_pod_metadata::pod_ownership_observations_retain_exact_routes
}

pub fn prefix_starts_at_the_first_byte() {
    let marker: &[u8] = &[b'a'];
    let first: &[u8] = &[b'a', b'b'];
    let last: &[u8] = &[b'b', b'a'];
    proof {
        assert(marker@ =~= seq![b'a']);
        assert(first@ =~= seq![b'a', b'b']);
        assert(last@ =~= seq![b'b', b'a']);
    }
    let equal = cleanup_prefix(marker, marker);
    let starts = cleanup_prefix(first, marker);
    let ends = cleanup_prefix(last, marker);
    let short = cleanup_prefix(marker, first);
    assert(equal && starts && !ends && !short); // checks cleanup_prefix_rule with native_cleanup_pod_metadata::prefix_starts_at_the_first_byte in native_cleanup_pod_metadata::parent_gates_use_exact_provider_observations
}

pub fn every_direct_pod_signal_blocks_absence() {
    proof { reveal_strlit("claim"); reveal_strlit("other"); }
    let name = cleanup_pod_pending(true, false, None, "claim", false);
    let tracking = cleanup_pod_pending(false, true, None, "claim", false);
    let label = cleanup_pod_pending(false, false, Some("claim"), "claim", false);
    let owner = cleanup_pod_pending(false, false, None, "claim", true);
    let clean = cleanup_pod_pending(false, false, Some("other"), "claim", false);
    assert(name && tracking && label && owner && !clean); // checks cleanup_pod_pending_rule with native_cleanup_pod_metadata::every_direct_pod_signal_blocks_absence in native_cleanup_pod_metadata::each_retained_pod_signal_holds_the_watch
}

pub fn a_member_owner_blocks_when_the_claim_does_not_match() {
    proof { reveal_strlit("claim"); reveal_strlit("other"); reveal_strlit("Pod"); reveal_strlit("SandboxClaim"); }
    let member = cleanup_pod_owner_matches("other", "Pod", "other", "claim", "claim", true);
    let claim_uid = cleanup_pod_owner_matches("claim", "Pod", "other", "claim", "claim", false);
    let claim_name = cleanup_pod_owner_matches("other", "SandboxClaim", "claim", "claim", "claim", false);
    let foreign = cleanup_pod_owner_matches("other", "Pod", "other", "claim", "claim", false);
    assert(member && claim_uid && claim_name && !foreign); // checks cleanup_pod_owner_rule with native_cleanup_pod_metadata::a_member_owner_blocks_when_the_claim_does_not_match in native_cleanup_pod_metadata::each_retained_pod_signal_holds_the_watch
}

pub fn later_retained_owner_is_observed() {
    proof { reveal_strlit("other"); reveal_strlit("pod"); reveal_strlit("member"); reveal_strlit("claim"); reveal_strlit("SandboxClaim"); }
    let owners: &[(&str, &str, &str, bool)] = &[
        ("other", "pod", "other", false),
        ("member", "pod", "other", true),
    ];
    let foreign: &[(&str, &str, &str, bool)] = &[("other", "pod", "other", false)];
    proof {
        assert(owners@ =~= seq![("other", "pod", "other", false), ("member", "pod", "other", true)]);
        assert(foreign@ =~= seq![("other", "pod", "other", false)]);
    }
    let retained = cleanup_has_pod_owner(owners, "claim", "claim");
    let absent = cleanup_has_pod_owner(foreign, "claim", "claim");
    assert(retained && !absent); // checks cleanup_pod_owners_rule with native_cleanup_pod_metadata::later_retained_owner_is_observed in native_cleanup_pod_metadata::each_retained_pod_signal_holds_the_watch
}

pub fn only_an_unnamed_valid_route_reads_a_parent() {
    let valid = cleanup_parent_read_admitted(false, true, true);
    let named = cleanup_parent_read_admitted(true, true, true);
    let bad_name = cleanup_parent_read_admitted(false, false, true);
    let bad_uid = cleanup_parent_read_admitted(false, true, false);
    assert(valid && !named && !bad_name && !bad_uid); // checks cleanup_parent_read_admitted_rule with native_cleanup_pod_metadata::only_an_unnamed_valid_route_reads_a_parent in native_cleanup_pod_metadata::parent_gates_use_exact_provider_observations
}

pub fn only_one_valid_foreign_controller_qualifies() {
    let good = cleanup_parent_controller(1, true, true, true, true);
    let missing = cleanup_parent_controller(0, true, true, true, true);
    let two = cleanup_parent_controller(2, true, true, true, true);
    let wrong_route = cleanup_parent_controller(1, false, true, true, true);
    let wrong_name = cleanup_parent_controller(1, true, false, true, true);
    let wrong_uid = cleanup_parent_controller(1, true, true, false, true);
    let retained = cleanup_parent_controller(1, true, true, true, false);
    assert(good && !missing && !two && !wrong_route && !wrong_name && !wrong_uid && !retained); // checks cleanup_parent_controller_rule with native_cleanup_pod_metadata::only_one_valid_foreign_controller_qualifies in native_cleanup_pod_metadata::parent_gates_use_exact_provider_observations
}

pub fn cold_orphans_need_a_full_claim_name_and_uid(name: &[u8])
    requires cleanup_prefix_rule(name@, b"cma-claim-"@, true),
        cleanup_hex_rule(name@.subrange(10, name.len() as int), 48, true),
{
    let good = cleanup_cold_orphan(name, true);
    let no_uid = cleanup_cold_orphan(name, false);
    let short = cleanup_cold_orphan(b"cma-claim-aa", true);
    assert(good && !no_uid && !short); // checks cleanup_cold_orphan_rule with native_cleanup_pod_metadata::cold_orphans_need_a_full_claim_name_and_uid in native_cleanup_pod_metadata::orphan_requires_cold_or_exact_warm_pool_evidence
}

pub fn a_same_pool_orphan_needs_all_four_observations(config: &str, other_config: &str)
    requires config@ != other_config@,
{
    proof { reveal_strlit("tracking"); reveal_strlit("other"); }
    let good = cleanup_warm_orphan(config, config, Some("tracking"), "tracking", true, true, true, true);
    let unbound = cleanup_warm_orphan(config, config, Some("tracking"), "tracking", true, false, true, true);
    let changed = cleanup_warm_orphan(config, other_config, Some("tracking"), "tracking", true, true, true, true);
    let live = cleanup_warm_orphan(config, config, Some("tracking"), "tracking", true, true, false, true);
    let untracked = cleanup_warm_orphan(config, config, Some("other"), "tracking", true, true, true, true);
    let foreign = cleanup_warm_orphan(config, other_config, None, "tracking", false, false, false, true);
    let bad_suffix = cleanup_warm_orphan(config, other_config, None, "tracking", false, false, false, false);
    assert(good && !unbound && !changed && !live && !untracked && foreign && !bad_suffix); // checks cleanup_warm_orphan_rule with native_cleanup_pod_metadata::a_same_pool_orphan_needs_all_four_observations in native_cleanup_pod_metadata::orphan_requires_cold_or_exact_warm_pool_evidence
}

}
