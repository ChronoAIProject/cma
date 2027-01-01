use cma_sandbox_adapter::native_pool_runtime_admission_policy::*;
use vstd::prelude::*;

verus! {

pub fn retired_home_origin_belongs_to_original_member() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = retirement_origin_matches("a", Some("a"), "a", "a");
    let replacement = retirement_origin_matches("b", Some("a"), "a", "a");
    let different = retirement_origin_matches("a", Some("b"), "a", "a");
    let missing = retirement_origin_matches("a", None, "a", "a");
    assert(exact && !replacement && !different && !missing); // checks retirement_runtime_origin_rule with native_pool_runtime_admission::retired_home_origin_belongs_to_original_member in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn admission_accepts_absent_or_exact_owner_only() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let absent = runtime_admission_owner_allowed(None, "a");
    let exact = runtime_admission_owner_allowed(Some("a"), "a");
    let wrong = runtime_admission_owner_allowed(Some("b"), "a");
    assert(absent && exact && !wrong); // checks runtime_owner_rule with native_pool_runtime_admission::admission_accepts_absent_or_exact_owner_only in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn native_annotation_exception_requires_the_exact_value_and_original_keys() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("cma/sandbox"); reveal_strlit("cma/runtime-generation"); reveal_strlit("other"); }
    let absent = runtime_admission_annotation_allowed(false, "other", "a", None);
    let original_id = runtime_admission_annotation_allowed(true, "cma/sandbox", "a", Some("a"));
    let original_generation = runtime_admission_annotation_allowed(true, "cma/runtime-generation", "a", Some("a"));
    let wrong = runtime_admission_annotation_allowed(true, "cma/sandbox", "a", Some("b"));
    let wrong_key = runtime_admission_annotation_allowed(true, "other", "a", Some("a"));
    let legacy = runtime_admission_annotation_allowed(false, "cma/sandbox", "a", Some("a"));
    assert(absent && original_id && original_generation && !wrong && !wrong_key && !legacy); // checks runtime_annotation_rule with native_pool_runtime_admission::native_annotation_exception_requires_the_exact_value_and_original_keys in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn admission_requires_no_pinned_spec_and_no_nonrunning_mode() {
    proof { reveal_strlit("Running"); reveal_strlit("Suspended"); }
    let absent = runtime_admission_mode_allowed(false, None);
    let running = runtime_admission_mode_allowed(false, Some("Running"));
    let suspended = runtime_admission_mode_allowed(false, Some("Suspended"));
    let already_pinned = runtime_admission_mode_allowed(true, Some("Running"));
    assert(absent && running && !suspended && !already_pinned); // checks runtime_mode_rule with native_pool_runtime_admission::admission_requires_no_pinned_spec_and_no_nonrunning_mode in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn same_claim_may_gain_an_assignment_but_never_change_one() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let first = runtime_admission_claim_matches(("a", "b", None), ("a", "b", Some("a")));
    let unchanged = runtime_admission_claim_matches(("a", "b", Some("a")), ("a", "b", Some("a")));
    let wrong_member = runtime_admission_claim_matches(("a", "b", Some("a")), ("a", "b", Some("b")));
    let absent = runtime_admission_claim_matches(("a", "b", Some("a")), ("a", "b", None));
    let wrong_uid = runtime_admission_claim_matches(("a", "b", None), ("a", "a", None));
    let wrong_name = runtime_admission_claim_matches(("a", "b", None), ("b", "b", None));
    assert(first && unchanged && !wrong_member && !absent && !wrong_uid && !wrong_name); // checks runtime_claim_rule with native_pool_runtime_admission::same_claim_may_gain_an_assignment_but_never_change_one in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn claim_runtime_generation_requires_exact_present_text() {
    proof { reveal_strlit("1"); reveal_strlit("01"); }
    let exact = runtime_admission_generation(Some("1"), "1");
    let alternate = runtime_admission_generation(Some("01"), "1");
    let absent = runtime_admission_generation(None, "1");
    assert(exact && !alternate && !absent); // checks runtime_generation_rule with native_pool_runtime_admission::claim_runtime_generation_requires_exact_present_text in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn image_upgrade_never_uses_original_running_pool_image_exception() {
    let original = runtime_admission_pool_image(false, true);
    let upgrade = runtime_admission_pool_image(true, true);
    let not_running = runtime_admission_pool_image(false, false);
    assert(original && !upgrade && !not_running); // checks runtime_pool_image_rule with native_pool_runtime_admission::image_upgrade_never_uses_original_running_pool_image_exception in native_pool_runtime_admission::native_publication_preserves_original_member_authority
}

pub fn runtime_publication_checks_every_requested_annotation() {
    proof {
        reveal_strlit("cma/sandbox"); reveal_strlit("not-allowed"); reveal_strlit("requested");
    }
    let allowed = ("cma/sandbox", "requested", Some("requested"));
    let refused = ("not-allowed", "requested", Some("requested"));
    let exact: &[(&str, &str, Option<&str>)] = &[allowed];
    let changed: &[(&str, &str, Option<&str>)] = &[allowed, refused];
    let native = runtime_admission_annotations_allowed(exact, true);
    let bad_native = runtime_admission_annotations_allowed(changed, true);
    let legacy = runtime_admission_annotations_allowed(exact, false);
    assert(native && !bad_native && !legacy); // checks runtime_annotations_rule with native_pool_runtime_admission::runtime_publication_checks_every_requested_annotation in native_pool_runtime_admission::native_publication_checks_every_requested_annotation
}

}
