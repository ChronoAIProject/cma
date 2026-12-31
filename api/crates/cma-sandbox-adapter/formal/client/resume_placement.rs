use cma_sandbox_adapter::resume_placement_policy::*;
use vstd::prelude::*;

verus! {

pub fn identity_requires_the_original_present_value() {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let exact = placement_identity(Some("one"), "one");
    let foreign = placement_identity(Some("two"), "one");
    let unknown = placement_identity(None, "one");
    assert(exact && !foreign && !unknown); // checks placement_identity_rule with resume_placement::identity_requires_the_original_present_value in resume_placement::native_resume_attachment_qualifies_each_link
}

pub fn bound_resources_cannot_be_deleting() {
    proof { reveal_strlit("Bound"); reveal_strlit("Pending"); }
    let bound = placement_bound(false, Some("Bound"));
    let deleting = placement_bound(true, Some("Bound"));
    let pending = placement_bound(false, Some("Pending"));
    let unknown = placement_bound(false, None);
    assert(bound && !deleting && !pending && !unknown); // checks placement_bound_rule with resume_placement::bound_resources_cannot_be_deleting in resume_placement::native_resume_attachment_qualifies_each_link
}

pub fn attachment_requires_exact_healthy_volume_binding() {
    proof { reveal_strlit("node"); reveal_strlit("driver"); reveal_strlit("volume"); reveal_strlit("other"); }
    let retained = ("node", "driver", "volume");
    let matched = ("node", "driver", Some("volume"));
    let exact = attachment_matches(false, matched, retained, Some((true, false)));
    let deleting = attachment_matches(true, matched, retained, Some((true, false)));
    let detached = attachment_matches(false, matched, retained, Some((false, false)));
    let detach_error = attachment_matches(false, matched, retained, Some((true, true)));
    let unknown = attachment_matches(false, matched, retained, None);
    let wrong_node = attachment_matches(false, ("other", "driver", Some("volume")), retained, Some((true, false)));
    let wrong_driver = attachment_matches(false, ("node", "other", Some("volume")), retained, Some((true, false)));
    let wrong_source = attachment_matches(false, ("node", "driver", Some("other")), retained, Some((true, false)));
    let no_source = attachment_matches(false, ("node", "driver", None), retained, Some((true, false)));
    assert(exact && !deleting && !detached && !detach_error && !unknown && !wrong_node && !wrong_driver && !wrong_source && !no_source); // checks attachment_matches_rule with resume_placement::attachment_requires_exact_healthy_volume_binding in resume_placement::native_resume_attachment_qualifies_each_link
}

pub fn request_generation_and_digest_must_match() {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let retained = (3u64, "one");
    let exact = placement_request_matches((Some(3), Some("one")), retained);
    let wrong_generation = placement_request_matches((Some(4), Some("one")), retained);
    let wrong_digest = placement_request_matches((Some(3), Some("two")), retained);
    let unknown = placement_request_matches((None, None), retained);
    assert(exact && !wrong_generation && !wrong_digest && !unknown); // checks placement_request_matches_rule with resume_placement::request_generation_and_digest_must_match in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn both_home_uids_are_required() {
    proof { reveal_strlit("pod-home"); reveal_strlit("disk-home"); reveal_strlit("other"); }
    let retained = ("pod-home", "disk-home");
    let exact = placement_home_matches(retained, retained);
    let wrong_member = placement_home_matches(("other", "disk-home"), retained);
    let wrong_claim = placement_home_matches(("pod-home", "other"), retained);
    assert(exact && !wrong_member && !wrong_claim); // checks placement_home_matches_rule with resume_placement::both_home_uids_are_required in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn only_a_strictly_newer_generation_can_succeed() {
    let newer = placement_advances(8, 9);
    let current = placement_advances(8, 8);
    let older = placement_advances(8, 7);
    assert(newer && !current && !older); // checks placement_advances_rule with resume_placement::only_a_strictly_newer_generation_can_succeed in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn freshness_preserves_the_inclusive_limit_and_time_direction() {
    let fresh = pause_is_fresh(Some(60_100), 100);
    let stale = pause_is_fresh(Some(60_101), 100);
    let backwards = pause_is_fresh(Some(99), 100);
    let unavailable = pause_is_fresh(None, 100);
    assert(fresh && !stale && !backwards && !unavailable); // checks pause_is_fresh_rule with resume_placement::freshness_preserves_the_inclusive_limit_and_time_direction in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn the_last_accepted_record_is_exactly_2048_bytes() {
    let limit = placement_record_fits(2048);
    let over = placement_record_fits(2049);
    assert(limit && !over); // checks placement_record_fits_rule with resume_placement::the_last_accepted_record_is_exactly_2048_bytes in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn source_pod_requires_ownership_and_a_live_uid() {
    let valid = placement_pod_live(true, false, Some("pod-uid"));
    let unowned = placement_pod_live(false, false, Some("pod-uid"));
    let deleting = placement_pod_live(true, true, Some("pod-uid"));
    let no_uid = placement_pod_live(true, false, None);
    assert(valid && !unowned && !deleting && !no_uid); // checks placement_pod_live_rule with resume_placement::source_pod_requires_ownership_and_a_live_uid in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn attachment_uid_requires_bytes_and_excludes_controls() {
    let empty = placement_attachment_uid(0, false);
    let limit = placement_attachment_uid(253, false);
    let over = placement_attachment_uid(254, false);
    let control = placement_attachment_uid(3, true);
    assert(!empty && limit && !over && !control); // checks placement_attachment_uid_rule with resume_placement::attachment_uid_requires_bytes_and_excludes_controls in resume_placement::native_resume_attachment_qualifies_each_link
}

pub fn placement_node_requires_the_entire_label_sequence() {
    let limit = placement_node_name(253, true);
    let over = placement_node_name(254, true);
    let empty_label = placement_node_name(0, false);
    assert(limit && !over && !empty_label); // checks placement_node_name_rule with resume_placement::placement_node_requires_the_entire_label_sequence in resume_placement::native_resume_records_preserve_shape_and_authority
}

pub fn only_present_placement_requires_native_home() {
    let absent_legacy = placement_native_record(None::<u8>, false);
    let absent_native = placement_native_record(None::<u8>, true);
    let legacy = placement_native_record(Some(7u8), false);
    let native = placement_native_record(Some(7u8), true);
    assert(absent_legacy == Ok(None) && absent_native == Ok(None) && legacy == Err(()) && native == Ok(Some(7))); // checks placement_native_record_rule with resume_placement::only_present_placement_requires_native_home in resume_placement::native_resume_records_preserve_shape_and_authority
}

}
