use cma_sandbox_adapter::native_runtime_rendering_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};

verus! {

pub fn retained_runtime_requires_the_original_member_name() {
    proof { reveal_strlit("member"); reveal_strlit("replacement"); }
    let original = retained_runtime_name_matches(Some("member"), "member");
    let replacement = retained_runtime_name_matches(Some("member"), "replacement");
    let missing = retained_runtime_name_matches(None, "member");
    assert(original && !replacement && !missing); // checks retained_runtime_name_rule with native_runtime_rendering::retained_runtime_requires_the_original_member_name in native_runtime_rendering::rendering_uses_original_member_generation_and_mounts
}

pub fn resumed_runtime_requires_native_home_and_a_new_generation() {
    let resumed = resumed_runtime_generation(true, 1, 2);
    let first_generation = resumed_runtime_generation(true, 0, 1);
    let same_generation = resumed_runtime_generation(true, 2, 2);
    let previous_generation = resumed_runtime_generation(true, 3, 2);
    let legacy = resumed_runtime_generation(false, 1, 2);
    assert(resumed && !first_generation && !same_generation && !previous_generation && !legacy); // checks resumed_runtime_generation_rule with native_runtime_rendering::resumed_runtime_requires_native_home_and_a_new_generation in native_runtime_rendering::rendering_uses_original_member_generation_and_mounts
}

pub fn both_missing_and_extra_runtime_mounts_fail() {
    let original = retained_runtime_mount_count_matches(3, 3);
    let missing = retained_runtime_mount_count_matches(2, 3);
    let extra = retained_runtime_mount_count_matches(4, 3);
    assert(original && !missing && !extra); // checks retained_runtime_mount_count_rule with native_runtime_rendering::both_missing_and_extra_runtime_mounts_fail in native_runtime_rendering::rendering_uses_original_member_generation_and_mounts
}

pub fn every_retained_runtime_mount_field_is_required() {
    proof {
        reveal_strlit("home"); reveal_strlit("/home"); reveal_strlit("sub");
        reveal_strlit("claim"); reveal_strlit("other");
    }
    let expected = ("home", "/home", "sub", "claim");
    let original = retained_runtime_mount_matches(("home", "/home", Some("sub"), false, "claim"), expected);
    let wrong_name = retained_runtime_mount_matches(("other", "/home", Some("sub"), false, "claim"), expected);
    let wrong_path = retained_runtime_mount_matches(("home", "other", Some("sub"), false, "claim"), expected);
    let wrong_sub = retained_runtime_mount_matches(("home", "/home", Some("other"), false, "claim"), expected);
    let missing_sub = retained_runtime_mount_matches(("home", "/home", None, false, "claim"), expected);
    let read_only = retained_runtime_mount_matches(("home", "/home", Some("sub"), true, "claim"), expected);
    let wrong_claim = retained_runtime_mount_matches(("home", "/home", Some("sub"), false, "other"), expected);
    assert(original && !wrong_name && !wrong_path && !wrong_sub && !missing_sub && !read_only && !wrong_claim); // checks retained_runtime_mount_rule with native_runtime_rendering::every_retained_runtime_mount_field_is_required in native_runtime_rendering::rendering_uses_original_member_generation_and_mounts
}

pub fn every_ordered_retained_runtime_mount_is_required() {
    let exact = retained_runtime_mount_set_matches(true, true, true, true);
    let extra = retained_runtime_mount_set_matches(false, true, true, true);
    let wrong_home = retained_runtime_mount_set_matches(true, false, true, true);
    let wrong_state = retained_runtime_mount_set_matches(true, true, false, true);
    let wrong_transfer = retained_runtime_mount_set_matches(true, true, true, false);
    assert(exact && !extra && !wrong_home && !wrong_state && !wrong_transfer); // checks retained_runtime_mount_set_rule with native_runtime_rendering::every_ordered_retained_runtime_mount_is_required in native_runtime_rendering::retained_runtime_mounts_preserve_order_and_claim
}

pub fn identity_is_exact_and_the_generation_cannot_go_back() {
    proof { reveal_strlit("ok"); reveal_strlit("different"); }
    let expected = ("ok", "ok", "ok", 2, "ok");
    let exact = retained_runtime_identity_matches(("ok", "ok", "ok", 2, Some("ok")), expected);
    let later = retained_runtime_identity_matches(("ok", "ok", "ok", 3, Some("ok")), expected);
    let stale = retained_runtime_identity_matches(("ok", "ok", "ok", 1, Some("ok")), expected);
    let fingerprint = retained_runtime_identity_matches(("different", "ok", "ok", 2, Some("ok")), expected);
    let sandbox = retained_runtime_identity_matches(("ok", "different", "ok", 2, Some("ok")), expected);
    let contract = retained_runtime_identity_matches(("ok", "ok", "different", 2, Some("ok")), expected);
    let owner = retained_runtime_identity_matches(("ok", "ok", "ok", 2, Some("different")), expected);
    let absent = retained_runtime_identity_matches(("ok", "ok", "ok", 2, None), expected);
    assert(exact && later && !stale && !fingerprint && !sandbox && !contract && !owner && !absent); // checks retained_runtime_identity_rule with native_runtime_rendering::identity_is_exact_and_the_generation_cannot_go_back in native_runtime_rendering::complete_retained_runtime_admission_requires_every_original_field
}

pub fn reserved_runtime_metadata_checks_the_complete_key_list() {
    proof {
        reveal_strlit("cma/native-");
        reveal_strlit("cma/native-home");
        reveal_strlit("cma/native");
        reveal_strlit("cma/agent-sandbox-spec");
        reveal_strlit("other");
        assert("cma/native-".spec_bytes().len() == 11) by (compute);
        assert("cma/native-home".spec_bytes().len() == 15) by (compute);
        assert("cma/native-"@ =~= seq!['c', 'm', 'a', '/', 'n', 'a', 't', 'i', 'v', 'e', '-']);
        assert("cma/native-home"@ =~=
            seq!['c', 'm', 'a', '/', 'n', 'a', 't', 'i', 'v', 'e', '-', 'h', 'o', 'm', 'e']);
        assert(is_ascii_chars("cma/native-"@) && is_ascii_chars("cma/native-home"@));
        is_ascii_chars_encode_utf8("cma/native-"@);
        is_ascii_chars_encode_utf8("cma/native-home"@);
        assert("cma/native-".spec_bytes() =~=
            seq![b'c', b'm', b'a', b'/', b'n', b'a', b't', b'i', b'v', b'e', b'-']);
        assert("cma/native-home".spec_bytes() =~=
            seq![b'c', b'm', b'a', b'/', b'n', b'a', b't', b'i', b'v', b'e', b'-',
                 b'h', b'o', b'm', b'e']);
        assert("cma/native".spec_bytes().len() == 10) by (compute);
        assert("other".spec_bytes().len() == 5) by (compute);
    }
    let annotation = "cma/agent-sandbox-spec";
    let absent: &[&str] = &[];
    let clear: &[&str] = &["other", "cma/native"];
    let prefix_first: &[&str] = &["cma/native-", "other"];
    let prefix_last: &[&str] = &["other", "cma/native-home"];
    let exact_last: &[&str] = &["other", annotation];
    let empty = retained_runtime_has_reserved_metadata(absent, annotation);
    let clean = retained_runtime_has_reserved_metadata(clear, annotation);
    let first = retained_runtime_has_reserved_metadata(prefix_first, annotation);
    let last = retained_runtime_has_reserved_metadata(prefix_last, annotation);
    let exact = retained_runtime_has_reserved_metadata(exact_last, annotation);
    assert(!empty && !clean && first && last && exact); // checks retained_runtime_reserved_metadata_rule with native_runtime_rendering::reserved_runtime_metadata_checks_the_complete_key_list in native_runtime_rendering::complete_retained_runtime_admission_requires_every_original_field
}

pub fn launch_requires_only_the_expected_supervisor_and_no_reserved_fields() {
    proof { reveal_strlit("ok"); reveal_strlit("different"); }
    let expected = ("ok", "ok");
    let exact = retained_runtime_launch_matches(("ok", Some("ok"), 1, None, true, false), expected);
    let image = retained_runtime_launch_matches(("different", Some("ok"), 1, None, true, false), expected);
    let command = retained_runtime_launch_matches(("ok", Some("different"), 1, None, true, false), expected);
    let empty = retained_runtime_launch_matches(("ok", None, 0, None, true, false), expected);
    let extra = retained_runtime_launch_matches(("ok", Some("ok"), 2, None, true, false), expected);
    let timeout = retained_runtime_launch_matches(("ok", Some("ok"), 1, Some(0), true, false), expected);
    let resources = retained_runtime_launch_matches(("ok", Some("ok"), 1, None, false, false), expected);
    let reserved = retained_runtime_launch_matches(("ok", Some("ok"), 1, None, true, true), expected);
    assert(exact && !image && !command && !empty && !extra && !timeout && !resources && !reserved); // checks retained_runtime_launch_rule with native_runtime_rendering::launch_requires_only_the_expected_supervisor_and_no_reserved_fields in native_runtime_rendering::complete_retained_runtime_admission_requires_every_original_field
}

pub fn environment_matches_all_runtime_coordinates_without_a_token() {
    proof { reveal_strlit("ok"); reveal_strlit("different"); }
    let expected = ("ok", "ok", "ok");
    let exact = retained_runtime_environment_matches((Some("ok"), Some("ok"), Some("ok")), expected, false);
    let token = retained_runtime_environment_matches((Some("ok"), Some("ok"), Some("ok")), expected, true);
    let contract = retained_runtime_environment_matches((None, Some("ok"), Some("ok")), expected, false);
    let sandbox = retained_runtime_environment_matches((Some("ok"), Some("different"), Some("ok")), expected, false);
    let generation = retained_runtime_environment_matches((Some("ok"), Some("ok"), Some("different")), expected, false);
    assert(exact && !token && !contract && !sandbox && !generation); // checks retained_runtime_environment_rule with native_runtime_rendering::environment_matches_all_runtime_coordinates_without_a_token in native_runtime_rendering::complete_retained_runtime_admission_requires_every_original_field
}

pub fn both_runtime_home_paths_and_the_identity_are_required() {
    proof { reveal_strlit("identity"); reveal_strlit("/home"); reveal_strlit("different"); }
    let expected = ("identity", "/home");
    let exact = retained_runtime_environment_home_matches((Some("identity"), Some("/home"), Some("/home")), expected);
    let identity = retained_runtime_environment_home_matches((Some("different"), Some("/home"), Some("/home")), expected);
    let user = retained_runtime_environment_home_matches((Some("identity"), None, Some("/home")), expected);
    let runtime = retained_runtime_environment_home_matches((Some("identity"), Some("/home"), Some("different")), expected);
    assert(exact && !identity && !user && !runtime); // checks retained_runtime_environment_home_rule with native_runtime_rendering::both_runtime_home_paths_and_the_identity_are_required in native_runtime_rendering::complete_retained_runtime_admission_requires_every_original_field
}

}
