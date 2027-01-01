use cma_sandbox_adapter::home_snapshot_view_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_home_view_name_prefix(digest: &[u8]) {
    let prefix = home_view_name_prefix(digest);
    assert((prefix is None) == (digest@.len() < 52) // checks home_view_name_prefix_rule with home_snapshot_view_policy::check_home_view_name_prefix in home_snapshot_view::home_view_name_needs_52_digest_bytes
        && match prefix {
            Some(bytes) => bytes@.len() == 52
                && forall |i: int| 0 <= i < 52 ==> #[trigger] bytes@[i] == digest@[i],
            None => true,
        });
    let short = home_view_name_prefix(&[0u8; 51]);
    let exact = home_view_name_prefix(&[1u8; 52]);
    assert(short is None && exact is Some && exact->Some_0@.len() == 52);
}

pub fn check_distinct_home_view_name(view: &str, source: &str) {
    let distinct = distinct_home_view_name(view, source);
    assert(!distinct == (view@ == source@)); // checks distinct_home_view_name_rule with home_snapshot_view_policy::check_distinct_home_view_name in home_snapshot_view::home_view_never_reuses_the_source_pvc
    proof { reveal_strlit("view"); reveal_strlit("source"); }
    let different = distinct_home_view_name("view", "source");
    let same = distinct_home_view_name("view", "view");
    assert(different && !same);
}

pub fn check_home_view_binding(deleting: bool, phase: Option<&str>, volume: Option<&str>) {
    let result = home_view_binding(deleting, phase, volume);
    let ghost is_bound = phase is Some && phase->Some_0@ == "Bound"@;
    let ghost waiting = phase is None || phase is Some && phase->Some_0@ == "Pending"@;
    assert((result is Releasing) == deleting // checks home_view_binding_rule with home_snapshot_view_policy::check_home_view_binding in home_snapshot_view::home_view_binding_uses_the_original_phase_and_volume
        && ((result is Pending) == (!deleting && waiting))
        && ((result is Conflict) == (!deleting && !waiting && (!is_bound || volume is None)))
        && match result {
            HomeViewBinding::Bound(actual) =>
                !deleting && is_bound && volume is Some && actual@ == volume->Some_0@,
            _ => deleting || !is_bound || volume is None,
        }) by { reveal_strlit("Bound"); reveal_strlit("Pending"); }
    let waiting = home_view_binding(false, None, Some("old"));
    let no_volume = home_view_binding(false, Some("Bound"), None);
    let releasing = home_view_binding(true, Some("Bound"), None);
    proof { reveal_strlit("Bound"); reveal_strlit("Pending"); }
    assert(waiting is Pending && no_volume is Conflict && releasing is Releasing);
}

pub fn check_home_view_volume_name(text: &[char]) {
    let allowed = home_view_volume_name_valid(text);
    assert(!allowed == (text@.len() == 0 // checks home_view_volume_name_rule with home_snapshot_view_policy::check_home_view_volume_name in home_snapshot_view::home_view_binding_uses_the_original_phase_and_volume
        || whitespace(text@[0]) || whitespace(text@[text@.len() - 1])
        || exists |i: int| 0 <= i < text@.len()
            && ((#[trigger] text@[i] as u32) < 32 || 127 <= text@[i] as u32 <= 159))) by {
        if text@.len() > 0 {
            assert((forall |i: int| 0 <= i < text@.len() ==> !home_view_control_scalar(#[trigger] text@[i]))
                <==> !(exists |i: int| 0 <= i < text@.len()
                    && ((#[trigger] text@[i] as u32) < 32 || 127 <= text@[i] as u32 <= 159)));
        }
    }
    let good = home_view_volume_name_valid(&['a', ' ', 'b']);
    let surrounding = home_view_volume_name_valid(&['a', '\u{a0}']);
    let control = home_view_volume_name_valid(&['a', '\u{85}', 'b']);
    assert(good && !surrounding && !control);
}

spec fn view_text_changed(before: Option<&str>, after: Option<&str>) -> bool {
    (before is Some) != (after is Some)
        || (before is Some && after is Some && before->Some_0@ != after->Some_0@)
}

pub fn check_home_view_metadata(expected: HomeViewMetadata<'_>, observed: HomeViewMetadata<'_>) {
    let ghost owners = observed.owner_count;
    let ghost changed = view_text_changed(expected.namespace, observed.namespace)
        || view_text_changed(expected.name, observed.name) || view_text_changed(expected.controller, observed.controller);
    let result = home_view_metadata_matches(expected, observed);
    assert(!result == (owners > 0 || changed)); // checks home_view_metadata_rule with home_snapshot_view_policy::check_home_view_metadata in home_snapshot_view::home_view_keeps_exact_provider_custody
    let baseline = HomeViewMetadata {
        namespace: Some("home"), name: Some("view"), controller: Some("controller"), owner_count: 0,
    };
    let clean = home_view_metadata_matches(HomeViewMetadata { ..baseline }, HomeViewMetadata { ..baseline });
    let owned = home_view_metadata_matches(HomeViewMetadata { ..baseline }, HomeViewMetadata { owner_count: 1, ..baseline });
    assert(clean && !owned);
}

pub fn check_home_view_annotation(expected: Option<&str>, observed: Option<&str>) {
    let result = home_view_annotations_match(expected, observed);
    assert(!result == view_text_changed(expected, observed)); // checks home_view_annotation_rule with home_snapshot_view_policy::check_home_view_annotation in home_snapshot_view::home_view_keeps_exact_provider_custody
    let present = home_view_annotations_match(Some("recorded"), Some("recorded"));
    let absent = home_view_annotations_match(Some("recorded"), None);
    assert(present && !absent);
}

pub fn check_home_view_policy(
    mode: Option<&str>, selector: bool, attributes: Option<&str>, namespace: Option<&str>,
    expected: Option<HomeViewReference<'_>>, observed: Option<HomeViewReference<'_>>,
) {
    let ghost source_bad = match (expected, observed) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(required), Some(actual)) => view_text_changed(required.group, actual.group)
            || required.kind@ != actual.kind@ || required.name@ != actual.name@
            || (actual.namespace is Some && view_text_changed(actual.namespace, namespace)),
    };
    let result = home_view_policy_matches(mode, selector, attributes, namespace, expected, observed);
    assert(!result == (mode is Some && mode->Some_0@ != "Filesystem"@ // checks home_view_policy_rule with home_snapshot_view_policy::check_home_view_policy in home_snapshot_view::home_view_keeps_exact_provider_custody
        || selector || attributes is Some || source_bad));
    proof { reveal_strlit("home"); reveal_strlit("another"); }
    let expected = HomeViewReference { group: Some("snapshots"), kind: "Snapshot", name: "name", namespace: None };
    let local = HomeViewReference { namespace: Some("home"), ..expected };
    let foreign = HomeViewReference { namespace: Some("another"), ..expected };
    let accepted = home_view_policy_matches(None, false, None, Some("home"), Some(expected), Some(local));
    let refused = home_view_policy_matches(None, false, None, Some("home"), Some(expected), Some(foreign));
    assert(accepted && !refused);
}

}
