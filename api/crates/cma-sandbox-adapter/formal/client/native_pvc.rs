use cma_sandbox_adapter::native_pvc_policy::*;
use vstd::prelude::*;

verus! {

pub fn legacy_pvc_uses_the_first_of_multiple_matching_controllers() {
    proof {
        reveal_strlit("agents.x-k8s.io/v1beta1"); reveal_strlit("Sandbox");
        reveal_strlit("v1"); reveal_strlit("Pod");
    }
    let pod = ("v1", "Pod", Some(true));
    let passive = ("agents.x-k8s.io/v1beta1", "Sandbox", Some(false));
    let controlling = ("agents.x-k8s.io/v1beta1", "Sandbox", Some(true));
    let mixed: &[(&str, &str, Option<bool>)] = &[pod, controlling, controlling];
    let last: &[(&str, &str, Option<bool>)] = &[pod, passive, controlling];
    let absent: &[(&str, &str, Option<bool>)] = &[pod, passive];
    let selected = native_pvc_first_controller(mixed);
    let selected_last = native_pvc_first_controller(last);
    let missing = native_pvc_first_controller(absent);
    assert(selected == Some(1) && selected_last == Some(2) && missing.is_none()); // checks native_pvc_first_controller_rule with native_pvc::legacy_pvc_uses_the_first_of_multiple_matching_controllers in native_pvc::volume_origin_prefers_annotation_and_qualifies_the_first_controller
}

pub fn native_namespace_checks_both_inputs() {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let exact = native_pvc_namespace_matches(true, Some("original"), "original");
    let legacy = native_pvc_namespace_matches(false, Some("original"), "original");
    let wrong = native_pvc_namespace_matches(true, Some("other"), "original");
    let missing = native_pvc_namespace_matches(true, None, "original");
    assert(exact && !legacy && !wrong && !missing); // checks native_pvc_namespace_rule with native_pvc::native_namespace_checks_both_inputs in native_pvc::original_volume_authority_and_storage_are_required
}

pub fn the_original_live_pvc_requires_name_uid_and_version() {
    proof { reveal_strlit("exact"); reveal_strlit("other"); reveal_strlit(""); reveal_strlit("1"); }
    let exact = native_pvc_identity_matches(("exact", Some("exact"), Some("1")), ("exact", "exact"), false);
    let name = native_pvc_identity_matches(("other", Some("exact"), Some("1")), ("exact", "exact"), false);
    let uid = native_pvc_identity_matches(("exact", Some("other"), Some("1")), ("exact", "exact"), false);
    let absent_uid = native_pvc_identity_matches(("exact", None, Some("1")), ("exact", "exact"), false);
    let no_version = native_pvc_identity_matches(("exact", Some("exact"), None), ("exact", "exact"), false);
    let empty_version = native_pvc_identity_matches(("exact", Some("exact"), Some("")), ("exact", "exact"), false);
    let deleting = native_pvc_identity_matches(("exact", Some("exact"), Some("1")), ("exact", "exact"), true);
    assert(exact && !name && !uid && !absent_uid && !no_version && !empty_version && !deleting); // checks native_pvc_identity_rule with native_pvc::the_original_live_pvc_requires_name_uid_and_version in native_pvc::original_volume_authority_and_storage_are_required
}

pub fn storage_accepts_only_the_original_shape_and_no_references() {
    proof { reveal_strlit("Filesystem"); reveal_strlit("Block"); }
    let shape = (true, true, Some("Filesystem"), true);
    let none = (false, false, false, false);
    let exact = native_pvc_storage_matches(shape, none);
    let default = native_pvc_storage_matches((true, true, None, true), none);
    let storage = native_pvc_storage_matches((false, true, Some("Filesystem"), true), none);
    let access = native_pvc_storage_matches((true, false, Some("Filesystem"), true), none);
    let mode = native_pvc_storage_matches((true, true, Some("Block"), true), none);
    let resources = native_pvc_storage_matches((true, true, Some("Filesystem"), false), none);
    let source = native_pvc_storage_matches(shape, (true, false, false, false));
    let reference = native_pvc_storage_matches(shape, (false, true, false, false));
    let selector = native_pvc_storage_matches(shape, (false, false, true, false));
    let attributes = native_pvc_storage_matches(shape, (false, false, false, true));
    assert(exact && default && !storage && !access && !mode && !resources && !source && !reference && !selector && !attributes); // checks native_pvc_storage_rule with native_pvc::storage_accepts_only_the_original_shape_and_no_references in native_pvc::original_volume_authority_and_storage_are_required
}

pub fn a_unique_controller_has_all_original_coordinates() {
    proof {
        reveal_strlit("agents.x-k8s.io/v1beta1"); reveal_strlit("Sandbox"); reveal_strlit("other");
        reveal_strlit("member"); reveal_strlit("uid");
    }
    let api = "agents.x-k8s.io/v1beta1";
    let owner = Some((api, "Sandbox", "member", "uid", Some(true)));
    let exact = native_pvc_owner_matches((1, owner), Some("member"), "uid");
    let multiple = native_pvc_owner_matches((2, owner), Some("member"), "uid");
    let missing = native_pvc_owner_matches((0, None), Some("member"), "uid");
    let api_wrong = native_pvc_owner_matches((1, Some(("other", "Sandbox", "member", "uid", Some(true)))), Some("member"), "uid");
    let kind = native_pvc_owner_matches((1, Some((api, "other", "member", "uid", Some(true)))), Some("member"), "uid");
    let name = native_pvc_owner_matches((1, owner), Some("other"), "uid");
    let uid = native_pvc_owner_matches((1, owner), Some("member"), "other");
    let role = native_pvc_owner_matches((1, Some((api, "Sandbox", "member", "uid", Some(false)))), Some("member"), "uid");
    let no_role = native_pvc_owner_matches((1, Some((api, "Sandbox", "member", "uid", None))), Some("member"), "uid");
    assert(exact && !multiple && !missing && !api_wrong && !kind && !name && !uid && !role && !no_role); // checks native_pvc_owner_rule with native_pvc::a_unique_controller_has_all_original_coordinates in native_pvc::original_volume_authority_and_storage_are_required
}

pub fn storage_projection_requires_both_original_checks() {
    let exact = native_pvc_storage_identity_matches(true, true);
    let identity = native_pvc_storage_identity_matches(false, true);
    let storage = native_pvc_storage_identity_matches(true, false);
    assert(exact && !identity && !storage); // checks native_pvc_storage_identity_rule with native_pvc::storage_projection_requires_both_original_checks in native_pvc::original_volume_authority_and_storage_are_required
}

pub fn both_labels_and_owner_are_independent_requirements() {
    let exact = native_pvc_binding_matches((true, true), true);
    let digest = native_pvc_binding_matches((false, true), true);
    let layout = native_pvc_binding_matches((true, false), true);
    let owner = native_pvc_binding_matches((true, true), false);
    assert(exact && !digest && !layout && !owner); // checks native_pvc_binding_rule with native_pvc::both_labels_and_owner_are_independent_requirements in native_pvc::original_volume_authority_and_storage_are_required
}

pub fn discovery_requires_the_exact_controller_role() {
    proof { reveal_strlit("agents.x-k8s.io/v1beta1"); reveal_strlit("Sandbox"); reveal_strlit("other"); }
    let exact = native_pvc_controller_reference("agents.x-k8s.io/v1beta1", "Sandbox", Some(true));
    let api = native_pvc_controller_reference("other", "Sandbox", Some(true));
    let kind = native_pvc_controller_reference("agents.x-k8s.io/v1beta1", "other", Some(true));
    let role = native_pvc_controller_reference("agents.x-k8s.io/v1beta1", "Sandbox", Some(false));
    let absent = native_pvc_controller_reference("agents.x-k8s.io/v1beta1", "Sandbox", None);
    assert(exact && !api && !kind && !role && !absent); // checks native_pvc_controller_reference_rule with native_pvc::discovery_requires_the_exact_controller_role in native_pvc::volume_origin_prefers_annotation_and_qualifies_the_first_controller
}

pub fn discovery_cannot_use_another_member_uid() {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let exact = native_pvc_owner_uid_matches(Some("original"), "original");
    let different = native_pvc_owner_uid_matches(Some("other"), "original");
    let absent = native_pvc_owner_uid_matches(None, "original");
    assert(exact && !different && !absent); // checks native_pvc_owner_uid_rule with native_pvc::discovery_cannot_use_another_member_uid in native_pvc::volume_origin_prefers_annotation_and_qualifies_the_first_controller
}

}
