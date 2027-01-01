use cma_sandbox_adapter::home_annotation_watch_policy::*;
use vstd::prelude::*;

verus! {

pub fn binding_watch_requires_the_original_nonempty_uid() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); reveal_strlit(""); }
    let original = home_watch_binding_uid(Some("uid"), "uid");
    let changed = home_watch_binding_uid(Some("other"), "uid");
    let empty = home_watch_binding_uid(Some(""), "uid");
    let missing = home_watch_binding_uid(None, "uid");
    assert(original is Original && changed is Changed && empty is Missing && missing is Missing); // checks home_watch_binding_uid_rule with native_home_annotation_watch::binding_watch_requires_the_original_nonempty_uid in native_home_annotation_watch::binding_watch_refuses_replacement_and_retains_cursor
}

pub fn only_ordinary_volume_watch_allows_a_named_read() {
    let normal = home_watch_can_read(false);
    let only_watch = home_watch_can_read(true);
    assert(normal && !only_watch); // checks home_watch_can_read_rule with native_home_annotation_watch::only_ordinary_volume_watch_allows_a_named_read in native_home_annotation_watch::volume_watch_only_skips_the_named_get
}

pub fn only_a_gone_response_clears_the_previous_cursor() {
    let gone = home_watch_clears_cursor(410);
    let conflict = home_watch_clears_cursor(409);
    let unavailable = home_watch_clears_cursor(503);
    assert(gone && !conflict && !unavailable); // checks home_watch_clears_cursor_rule with native_home_annotation_watch::only_a_gone_response_clears_the_previous_cursor in native_home_annotation_watch::binding_watch_refuses_replacement_and_retains_cursor
}

pub fn observed_pvc_keeps_the_requested_name() {
    proof { reveal_strlit("home"); reveal_strlit("other"); }
    let exact = home_watch_volume_matches("home", "home");
    let other = home_watch_volume_matches("other", "home");
    assert(exact && !other); // checks home_watch_volume_matches_rule with native_home_annotation_watch::observed_pvc_keeps_the_requested_name in native_home_annotation_watch::volume_watch_only_skips_the_named_get
}

}
